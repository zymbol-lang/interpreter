//! How much memory a program may take (D-35, decided by the author on
//! 2026-12-15; `zymbol-design/MEMORY_LIMITS.md`).
//!
//! The question is what a program that grows without end does to whoever runs
//! it. Before D-35 it took every byte of RAM and swap of the machine, and when
//! an allocation failed the process aborted with Rust's words and status 134:
//! `!?` caught nothing. These tests ask the consequence under a `max` small
//! enough to reach in a moment: each probe of § 1 ends in a `##Memory` that `!?`
//! catches, in both engines, and the program goes on; what cannot be caught
//! stops with Zymbol's words and status 1; a configuration nobody can read
//! stops `zymbol` with status 2 before anything runs.
//!
//! Every run points `XDG_CONFIG_HOME` at an empty directory, so a developer's
//! own `~/.config/zymbol/zymbol.toml` cannot change what is measured.

use assert_cmd::Command;
use predicates::str::contains;
use std::fs;
use std::path::Path;
use std::time::Duration;

fn zymbol(home: &Path) -> Command {
    let mut c = Command::cargo_bin("zymbol").expect("zymbol binary not found — run `cargo build` first");
    // Where the user's file is looked for: the second one on Windows.
    c.env("XDG_CONFIG_HOME", home)
        .env("APPDATA", home)
        .env_remove("ZYMBOL_MEMORY_RESERVE")
        .env_remove("ZYMBOL_MEMORY_RESERVE_MIN")
        .env_remove("ZYMBOL_MEMORY_SWAP")
        .env_remove("ZYMBOL_MEMORY_MAX")
        .timeout(Duration::from_secs(120));
    c
}

fn program(dir: &Path, src: &str) -> std::path::PathBuf {
    let p = dir.join("p.zy");
    fs::write(&p, src).unwrap();
    p
}

/// Runs `src` on both engines under `--max-memory 256MiB` and asserts the
/// program caught a `##Memory` and went on.
fn caught(src: &str) {
    let d = tempfile::tempdir().unwrap();
    let p = program(d.path(), src);
    for engine in ["--vm", "--tw"] {
        zymbol(d.path())
            .args(["run", engine, "--max-memory", "256MiB"])
            .arg(&p)
            .assert()
            .success()
            .stdout(contains("caught ##Memory"))
            .stdout(contains("after"));
    }
}

#[test]
fn a_string_that_doubles_is_caught() {
    caught(
        "s = \"abcdefgh\"\n\
         !? { @ { s = s $* 2 } } :! ##Memory { >> \"caught ##Memory\" ¶ }\n\
         >> \"after\" ¶\n",
    );
}

#[test]
fn an_array_that_grows_is_caught() {
    caught(
        "arr = []\ni = 0\n\
         !? { @ { arr = arr$+ i\n i = i + 1 } } :! ##Memory { >> \"caught ##Memory\" ¶ }\n\
         arr = []\n\
         >> \"after\" ¶\n",
    );
}

#[test]
fn many_small_values_are_caught() {
    caught(
        "a = [1, 2, 3, 4, 5, 6, 7, 8]\n\
         !? { @ { a = [a, a, a, a, [1, 2, 3]] } } :! ##Memory { >> \"caught ##Memory\" ¶ }\n\
         >> \"after\" ¶\n",
    );
}

#[test]
fn a_repetition_larger_than_any_memory_is_caught_before_it_is_built() {
    caught(
        "!? { s = \"x\" $* 100000000000\n >> s$# ¶ } :! ##Memory { >> \"caught ##Memory\" ¶ }\n\
         >> \"after\" ¶\n",
    );
}

#[test]
fn memory_is_its_own_family() {
    // A `:! ##Index` does not swallow it; the outer `:! ##Memory` does.
    caught(
        "!? {\n !? { s = \"x\" $* 100000000000 } :! ##Index { >> \"wrong family\" ¶ }\n\
         } :! ##Memory { >> \"caught ##Memory\" ¶ }\n\
         >> \"after\" ¶\n",
    );
}

#[test]
fn after_a_catch_the_program_can_free_and_go_on() {
    let d = tempfile::tempdir().unwrap();
    let p = program(
        d.path(),
        "arr = []\nveces = 0\n\
         @ veces < 2 {\n\
         !? { @ { arr = arr$+ 1 } } :! ##Memory { >> \"caught ##Memory\" ¶ }\n\
         arr = []\n veces = veces + 1\n}\n\
         >> \"twice\" ¶\n",
    );
    for engine in ["--vm", "--tw"] {
        zymbol(d.path())
            .args(["run", engine, "--max-memory", "256MiB"])
            .arg(&p)
            .assert()
            .success()
            .stdout(contains("caught ##Memory\ncaught ##Memory\ntwice"));
    }
}

#[cfg(unix)]
#[test]
fn what_cannot_be_foreseen_stops_with_zymbol_s_words() {
    // A command whose output is larger than the limit grows inside one
    // instruction: nothing can raise between two of its reallocations, so it
    // meets the hard line — and stops cleanly, not with Rust's abort.
    let d = tempfile::tempdir().unwrap();
    let p = program(
        d.path(),
        "!? { x = <\\ \"head -c 600000000 /dev/zero\" \\>\n >> x$# ¶ } :! { >> \"caught\" ¶ }\n",
    );
    for engine in ["--vm", "--tw"] {
        zymbol(d.path())
            .args(["run", engine, "--max-memory", "256MiB"])
            .arg(&p)
            .assert()
            .code(1)
            .stderr(contains("error: out of memory:"))
            .stderr(contains("the program's limit of 256 MiB"))
            .stderr(contains("— stopped"));
    }
}

#[test]
fn std_mem_reads_the_numbers_the_guard_uses() {
    let d = tempfile::tempdir().unwrap();
    let p = program(
        d.path(),
        "<# std/mem => m\n\
         >> (m::reserve() == 300 * 1024 * 1024) ¶\n\
         >> (m::total() <= 512 * 1024 * 1024) ¶\n\
         >> (m::available() > 0) \" \" (m::used() > 0) ¶\n",
    );
    for engine in ["--vm", "--tw"] {
        zymbol(d.path())
            .env("ZYMBOL_MEMORY_RESERVE", "300MiB")
            .args(["run", engine, "--max-memory", "512MiB"])
            .arg(&p)
            .assert()
            .success()
            .stdout("#1\n#1\n#1 #1\n");
    }
}

#[test]
fn a_configuration_nobody_can_read_stops_before_anything_runs() {
    let d = tempfile::tempdir().unwrap();
    let p = program(d.path(), ">> \"ran\" ¶\n");
    zymbol(d.path())
        .args(["run", "--max-memory", "4GB"])
        .arg(&p)
        .assert()
        .code(2)
        .stdout("")
        .stderr(contains("'GB' is not a unit Zymbol knows"));
    zymbol(d.path())
        .env("ZYMBOL_MEMORY_SWAP", "maybe")
        .arg("run")
        .arg(&p)
        .assert()
        .code(2)
        .stdout("")
        .stderr(contains("ZYMBOL_MEMORY_SWAP"));
    fs::create_dir_all(d.path().join("zymbol")).unwrap();
    fs::write(d.path().join("zymbol/zymbol.toml"), "[memory]\nreserva = \"1GiB\"\n").unwrap();
    zymbol(d.path())
        .arg("run")
        .arg(&p)
        .assert()
        .code(2)
        .stdout("")
        .stderr(contains("unknown key memory.reserva"));
}

#[test]
fn the_user_s_file_is_read() {
    let d = tempfile::tempdir().unwrap();
    fs::create_dir_all(d.path().join("zymbol")).unwrap();
    fs::write(d.path().join("zymbol/zymbol.toml"), "[memory]\nreserve = \"321MiB\"\n").unwrap();
    let p = program(d.path(), "<# std/mem => m\n>> (m::reserve() == 321 * 1024 * 1024) ¶\n");
    zymbol(d.path()).arg("run").arg(&p).assert().success().stdout("#1\n");
}

#[test]
fn a_program_that_fits_is_not_touched() {
    let d = tempfile::tempdir().unwrap();
    let p = program(d.path(), "s = \"ab\" $* 1000000\n>> s$# ¶\n");
    for engine in ["--vm", "--tw"] {
        zymbol(d.path())
            .args(["run", engine, "--max-memory", "256MiB"])
            .arg(&p)
            .assert()
            .success()
            .stdout("2000000\n")
            .stderr("");
    }
}

/// A sparse file of `size` bytes in `dir`: it takes no disk on Linux.
#[cfg(unix)]
fn sparse(dir: &Path, size: u64) -> std::path::PathBuf {
    let p = dir.join("sparse.bin");
    fs::File::create(&p).unwrap().set_len(size).unwrap();
    p
}

#[cfg(unix)]
#[test]
fn a_file_larger_than_the_limit_is_caught_before_it_is_read() {
    // `io::read` asks for the whole file at once; a request that alone passes
    // the limit can only be refused by ending the process, so the size is
    // asked first (2026-12-17: status 1 inside `!?`, until it was).
    let d = tempfile::tempdir().unwrap();
    let f = sparse(d.path(), 1 << 30);
    let src = format!(
        "<# std/io => io\n\
         !? {{ t = io::read(\"{0}\")\n >> t$# ¶ }} :! ##Memory {{ >> \"caught ##Memory\" ¶ }}\n\
         !? {{ b = io::read_bytes(\"{0}\")\n >> b$# ¶ }} :! ##Memory {{ >> \"caught ##Memory\" ¶ }}\n\
         >> \"after\" ¶\n",
        f.display()
    );
    caught(&src);
}

#[test]
fn cutting_a_text_into_lines_is_caught_inside_the_cut() {
    // One `$/` builds millions of values with no call and no loop turn in
    // between, where a pending `##Memory` is raised: it looks for one as it
    // goes (2026-12-17: it went on to the hard line, status 1).
    caught(
        "s = \"0123456789abcde\\n\" $* 4000000\n\
         !? { ls = s $/ \"\\n\"\n >> ls$# ¶ } :! ##Memory { >> \"caught ##Memory\" ¶ }\n\
         >> \"after\" ¶\n",
    );
}

#[cfg(unix)]
#[test]
fn a_file_larger_than_the_limit_is_read_by_parts() {
    // D-36: the cursor holds one part at a time — 1 GiB under 256 MiB.
    let d = tempfile::tempdir().unwrap();
    let f = sparse(d.path(), 1 << 30);
    let p = program(
        d.path(),
        &format!(
            "<# std/io => io\n\
             n = 0\n\
             from = 0\n\
             @ {{ (b, from) = io::read_bytes_at(\"{}\", from, 1048576)\n\
                  n = n + b$#\n\
                  ? from < 0 {{ @! }} }}\n\
             >> n ¶\n",
            f.display()
        ),
    );
    for engine in ["--vm", "--tw"] {
        zymbol(d.path())
            .args(["run", engine, "--max-memory", "256MiB"])
            .arg(&p)
            .assert()
            .success()
            .stdout("1073741824\n");
    }
}
