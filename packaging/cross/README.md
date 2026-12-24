# Building on one machine, testing on another

A small ARM board builds Zymbol slowly: a release build with `--features db`
takes about 20 minutes on a Raspberry Pi 4 and about 4 on an x86-64 desktop
cross-compiling for it. This directory holds what it takes to build on the fast
machine and run everything on the slow one, so the slow one answers only the
question that needs it: *does Zymbol work there*.

Measured on 2026-12-15 against a Raspberry Pi 4 (BCM2711, 4 × 1.8 GHz, 8 GB,
Debian 13 aarch64), v0.0.12 at `7c18d3b`:

| | on the Pi | cross-built on x86-64 |
|---|---|---|
| `cargo build --release --features db` | 19 min 32 s | 3 min 59 s |
| test binaries (`cargo test --no-run`) | over 20 min, stopped | 4 min 42 s |
| running the 1148 Rust tests | — | 1 min 04 s, including the copies over Wi-Fi |

## Setup, once

On the host (Debian; adjust package names elsewhere):

```sh
rustup target add aarch64-unknown-linux-gnu
sudo dpkg --add-architecture arm64
sudo apt update
sudo apt install gcc-aarch64-linux-gnu unixodbc-dev:arm64
```

`unixodbc-dev:arm64` is what `--features db` links against; without it the
build stops at the linker.

On the target:

- the same Rust toolchain is not needed, but **the repositories are**, at the
  same absolute path as on the host (`git clone` the same branch into the same
  directory). The test runner depends on it.
- `unixodbc` and `libsqliteodbc`, plus the `zymbol_sqlite` data source in
  `~/.odbc.ini`, for the `std/db` tests — see
  `zyquality/corpus/stdlib/README-odbc.md`.
- `node` for the JavaScript engines and `python3` for `zyq`, if the target is to
  run the ZyQuality gate as well.

An SSH host alias with key authentication, so nothing asks for a password:

```
# ~/.ssh/config on the host
Host pi
    HostName <address>
    User <user>
    IdentityFile ~/.ssh/id_ed25519_pi
    IdentitiesOnly yes
```

## Building

```sh
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
  cargo build --release --features db --target aarch64-unknown-linux-gnu
scp target/aarch64-unknown-linux-gnu/release/zymbol pi:<somewhere on its PATH>
```

The binary needs `libodbc.so.2` on the target, and nothing else beyond libc.

## Running the Rust tests on the target

```sh
ZY_REMOTE=pi \
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUNNER=$PWD/packaging/cross/remote-runner.sh \
  cargo test --release --features db --target aarch64-unknown-linux-gnu
```

Cargo builds every test binary on the host and hands each one to
`remote-runner.sh` instead of executing it. The runner copies it to the target
— to the same path — and runs it there with the `CARGO_*` variables cargo set.
The integration tests of `zymbol-cli` and `zymbol-lsp` start the `zymbol` and
`zymbol-lsp` binaries through `CARGO_BIN_EXE_*`; the runner copies those too.

What breaks without each part, all of it seen while this was first set up:

- without forwarding `CARGO_BIN_EXE_zymbol`, all 34 CLI tests fail at once with
  `CARGO_BIN_EXE_zymbol is unset`: cargo 1.100 puts test binaries under
  `build/<package>/<hash>/out/`, not `deps/`, so `assert_cmd`'s fallback no
  longer finds `zymbol` beside them;
- without `ssh -n` inside the loop, the first `ssh` swallows the rest of the
  variable list and the same 34 fail the same way;
- copying straight onto the target path fails with `dest open … Failure` when a
  process left behind by an earlier run still has that binary open (an orphaned
  `zymbol-lsp` did it). The runner copies under a temporary name and renames.

## Running ZyQuality on the target

`zyq` needs `python3` and finds `zymbol` on `PATH`:

```sh
ssh pi 'cd <repo>/zyquality && PATH=<dir of zymbol>:$PATH ./zyq suite'
```

The full gate took 36 min 21 s on the Pi 4 against 13 min 56 s on the x86-64
host, and passes once the ODBC data source exists.
