#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
#
# A cargo runner that executes a cross-built test binary on another machine
# over SSH — build on a fast host, run on the target (a Raspberry Pi, say).
#
#   ZY_REMOTE=pi \
#   CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
#   CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUNNER=$PWD/packaging/cross/remote-runner.sh \
#     cargo test --release --features db --target aarch64-unknown-linux-gnu
#
# ZY_REMOTE is anything `ssh` accepts as a destination; a Host alias in
# ~/.ssh/config with key authentication is what makes it non-interactive.
#
# The remote machine must hold this repository at the SAME absolute path as the
# host.  Every test binary, and every binary a CARGO_BIN_EXE_* variable names,
# is copied to that same path there, and run from the same working directory
# with cargo's CARGO_* variables.  That is what lets a test find its fixtures
# through CARGO_MANIFEST_DIR, and assert_cmd find `zymbol` through
# CARGO_BIN_EXE_zymbol: cargo 1.100 puts a test binary under
# target/<triple>/release/build/<package>/<hash>/out/, not in deps/, so the
# fallback that looks beside it finds nothing, and the variable is the only
# way.  Setup: packaging/cross/README.md.

set -u

remote=${ZY_REMOTE:-}
if [[ -z $remote ]]; then
    echo "remote-runner.sh: set ZY_REMOTE to the ssh destination that runs the tests" >&2
    exit 101
fi

bin=$1
shift

q() { printf '%q' "$1"; }

# `-n`: ssh must not read this script's stdin.  Inside the loop below it would
# swallow the rest of the variable list, and the test would run without them.
#
# Copied under a temporary name and renamed into place: a binary still running
# on the target — an LSP server a previous run left behind, say — cannot be
# overwritten ("Text file busy"), but it can be replaced.
put() {
    local tmp="$1.remote-runner.$$"
    ssh -n -o BatchMode=yes "$remote" "mkdir -p $(q "$(dirname "$1")")" \
        && scp -q "$1" "$remote:$tmp" \
        && ssh -n -o BatchMode=yes "$remote" "mv -f $(q "$tmp") $(q "$1")"
}

put "$bin" || exit 101

mapfile -t vars < <(env | grep -E '^CARGO_(BIN_EXE_[^=]*|MANIFEST_DIR|MANIFEST_PATH|PKG_[A-Z_]*|CRATE_NAME|TARGET_TMPDIR)=')
envs=""
for kv in "${vars[@]}"; do
    k=${kv%%=*}
    v=${kv#*=}
    if [[ $k == CARGO_BIN_EXE_* ]]; then
        put "$v" || exit 101
    fi
    envs+="$k=$(q "$v") "
done

args=$(printf '%q ' "$@")
exec ssh -o BatchMode=yes "$remote" "cd $(q "$PWD") && env $envs $(q "$bin") $args"
