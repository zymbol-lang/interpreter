# Implementation Plan — v0.0.12: public alpha — the terminal and text

> **Status: ready, not released.** The author set the release for 2026-12-24. Drafted on 2026-12-17 from the `v0.0.12` branch at
> `7292db2`, the day the last decision of the plan (D-36) landed. Part I is what has landed,
> Part II what remains before the tag. When the tag exists, this block says so and names it.
>
> **The plan is `ROADMAP_V0012_ES.md`** (in Spanish, the author's working language for it):
> the theme, the author's decisions D-01…D-38 with what each one turned down, and what is
> left to decide. This document is the account of what came of it, with the same skeleton as
> `IMPL_V0011.md`. Where the two disagree about what was decided, the plan is right; about
> what the branch holds, the branch is.
>
> **The gate figures below were measured on 2026-12-23** in a fresh clone of the `v0.0.12`
> branch of all 23 repositories — the siblings from GitHub, `interpreter` at `776edd9` from the
> local checkout, before it was pushed — against a release build with `--features db`. What
> `interpreter` has after that commit is documents only.

---

## What kind of release this is

The first release **announced as a public alpha** (D-01). The word is a label, not part of
the version: `Cargo.toml` says `0.0.12`, the tag will be `v0.0.12`, and `zymbol --version`
prints `zymbol 0.0.12 (alpha)`. As `0.0.12-alpha` no existing `.zyp` would have run — a
pre-release satisfies no `engine = ">=…"` requirement that does not name it.

Its theme is **the terminal and text** (D-04): of the 19 design decisions v0.0.11 left open,
15 were about one of the two, and one of them (DIS-ZYE-005) blocked stages 4 and 5 of
ZyEdit. What was outside the theme entered only if it was cheap or blocked something. One
thing entered outside that rule: **memory** (D-35), declared critical by the author on
2026-12-15 after an unbounded program rebooted the test Raspberry Pi; the incremental file
reading of D-36 came with it.

The branch was opened on 2026-11-22 in 23 repositories — the 22 of v0.0.11 and ZyTetris,
which entered the release cycle (D-02) — and pushed the same day (D-03).

## Part I — What landed

### The terminal (2026-11-22 to 2026-11-23)

| Decision | What a program has now | From |
|---|---|---|
| D-09 | inside `>>\|` the screen shows whole frames: what is drawn reaches the screen when the program waits, in one synchronized write; `@~ 0` shows the frame now | GAP-ZYE-015 |
| D-13 | Home, End, Page Up, Page Down, Delete, Shift+Tab and F1–F12 reach `<<\|` as glyphs (`⇱ ⇲ ⇞ ⇟ ⌦ ⇤ ①…⑫`), as the arrows do | DIS-ZYE-001 |
| D-14, D-15 | `<<\| k, m` (and `<<\|? k, m`): `m` is Shift = 1, Alt = 2, Ctrl = 4; Shift is reported only on keys that are not text | DIS-ZYE-002, -003 |
| D-16 | `>>~ (row, col)` with nothing to print shows the terminal's cursor there until it is moved or hidden | DIS-ZYE-004 |
| D-17 | a change of the window's size wakes `<<\|` with `'⤢'` | GAP-ZYE-012 |
| D-33 | Ctrl+/ arriving as `7` is the terminal's doing: closed, not asked of the terminal in this version | DIS-ZYE-003 |

The `--keys` script names every new key (`HOME`, `END`, `PGUP`, `PGDN`, `DEL`, `BACKTAB`,
`F1`…`F12`, `SHIFT+`, `ALT+`, `CTRL+`, `RESIZE rows cols`) and the cursor (`[cursor r,c]`). Two
instructions were added for it, `ReadKeyMods` and `ShowCursor`. The frame uncovered
ZYVM-033 (`¶` written as LF inside `>>|` by the VM, a staircase since v0.0.11); the
playground's keys, BUG-ZYB-006 and ZYJS-074; the formatter, GLB-153. All fixed.

### Text (2026-11-22 to 2026-12-07)

| Decision | What it is now | From |
|---|---|---|
| D-05 | texts and characters sort by code point in every engine, on every machine | BUG-TET-001, GAP-TET-002, ZYJS-073 |
| D-07 | `$^+` does not read a numeric text as a number; the numeric reading of `<` is not a total order | — |
| D-08 | `$^+`/`$^-` over elements with no natural order is a `##Type`, before anything moves | GLB-152 |
| D-18 | `std/text`: `upper`, `lower`, `fold`, Unicode's rules with no language | GAP-ZYE-010, GAP-TET-005 |
| D-19 | `tx::graphemes(s)`, UAX #29; a `Char` stays a code point | GAP-ZYE-007 |
| D-20 | names are read in NFC: one letter, one name, however it was typed | GAP-TET-003 |
| D-21 | the editor (LSP and playground) warns about two names with the same UTS #39 skeleton; `check` and `run` stay quiet | GAP-TET-004 |
| D-29 | `tx::utf8(s)`, `tx::from_utf8(b)`: a text and its UTF-8 bytes | C-2 of `CHARACTERS.md` |
| D-30 | one set of escapes for a String and a Char, `\n \t \r \0 \\ \' \" \{ \}`; any other is an error before running | C-1 of `CHARACTERS.md` |

The browser engines carry tables generated from the Unicode version of the Rust crates
they mirror — case mapping, grapheme breaks, normalization, confusable skeletons — each
held to the Rust binary by a suite of `web/tests/`. `std/term` in the browser measures
width with `unicode-width`'s own rule (ZYJS-075).

### Bytes (2026-11-24 to 2026-11-25)

The design is `zymbol-design/BYTES.md`. A byte is a `Char` from `0x00` to `0xFF`, the way
ZyBF already wrote it; no new type.

| Decision | What it is now | From |
|---|---|---|
| D-22 | `io::read_bytes(p)` gives a String with one Char per byte, `io::write_bytes(p, t)` writes it back; `io::read` still fails closed on invalid UTF-8 | GAP-ZYE-006 |
| D-23 | `0x\|…\|`, `0o\|…\|`, `0b\|…\|` never write fewer digits than a byte; `0d\|…\|` unpadded | — |
| D-24 | `##'n` and `##!` on a Char removed, refused before running with a help line | ERROR-BF-002 and the apps |
| D-25 | three doors, one per result: a base prefix gives the text in that base, `\|…\|` the character, `#\|…\|` the number | D-24's decimal |
| D-26 | `b[i]$~ v` writes a byte where it is, in the four engines: linear, not quadratic | B-2; ZYJS-076, ZYJS-077, ZYVM-034 |
| D-27 | `Char $* n` repeats the one-character text a Char is | B-3 |
| D-28 | `std/bits`: `and or xor shl shr not`, `to_le to_be from_le from_be`, `signed` | B-4, B-5 |

D-24 and D-25 change what a program may write. Every use in the corpus, ZyDDT, ZyBF,
ZyEdit, ZyTetris, ZyBank, GoL, GO and Zofía was migrated in the same change, and the
v0.0.11 manuals with them.

### Outside the theme: cheap, or blocking something

| | What | State |
|---|---|---|
| D-31 | `..` binds looser than arithmetic: `@ i:r1 + 1..r2 - 1` runs, in the four engines | BUG-ZYE-009, done 2026-12-07 |
| D-34 | `###"42"`, `##."42"`, `"12" + 1` say the form is `#\|text\|`; `check` refuses the cast when it knows the operand is a String | GAP-ZYE-008, done 2026-12-08 |
| BUG-ZYE-011 | the VM copied the whole array after `(a, k) = v[1]` and `v[1]$~ other` | done 2026-12-07 |
| BUG-ZYE-014 | `a$+[i] v` and `a$-[i..j]` cost the whole array, in the four engines | done 2026-12-07 |
| BUG-TET-009 | zyjs's `#\|text\|` with an integer past ±(2^53−1) gives the text back, as Rust | done 2026-12-17 |
| BUG-VMJS-001 | zyjs's `#^.N` rounds an exact tie to even and keeps the `.0`, as the other three | done 2026-12-17 |
| IDEA-TET-008 | `zymbol fmt` counts a negative number's own width | done 2026-12-17 |
| GoL | reads its two numeric arguments with `#\|text\|` | done 2026-12-17 |
| D-12 | `zyp.toml` warns about an unknown key (`W012`); one spelling, `desc` | done 2026-11-22 |
| GLB-155 | the language server did not end on `exit` while its client kept the pipe open, and every `zyq suite` left servers behind | done 2026-12-16 |

### The release's own tools (2026-11-22)

- **D-06**: `.zyb`, deferred twice in v0.0.11, is **dismissed**, with its reason written in
  `ROADMAP.md` § Bytecode File Format: it would save 1–15 ms over `zymbol run`.
- **D-10**: `engine = ">=0.0.9"` in serpiente, klingon and Chaturanga stays — measured
  against the v0.0.9 release binary when it was decided, and against v0.0.11's on 2026-12-23,
  it is true. It stopped being true for GO, which since D-25 writes characters with `|n|` and
  `#|c|`: GO, ZyBank and ZyTetris ask for `>=0.0.12`.
- **D-11**: without the SignPath secrets, the Windows release workflow builds the `.msi`
  and the signing job is *skipped*, not red.
- `gate.yml`'s unit-test job takes `zyquality`'s branch, and `verify-deb.sh` runs the
  tree-walker by name (`36aeeef`).
- Every GitHub Action runs on Node 24 (2026-12-17): `checkout@v7`, `cache@v6`,
  `setup-node@v7`, `setup-python@v7`, `upload-artifact@v7`, `download-artifact@v8`, in the
  interpreter's five workflows and `vscode`'s release. `web` was already there.

### The playground (2026-12-23)

Every example was opened and run in a browser, in both engines. `>>|` now draws a text by
grapheme cluster in `std/term`'s columns, and on the light theme a color asked for without a
background keeps enough contrast to be read. The published `zytetris.zyp` used `##!` on a Char
and no longer started: it and `go.zyp` are rebuilt from their repositories, and the gate now
compiles every program inside a `.zyp`. New: the game Farero and a tour of text and bytes.

### Memory (2026-12-15 to 2026-12-19)

**D-35, a limit read live, not written.** The design is `zymbol-design/MEMORY_LIMITS.md`
(M-1…M-5). Before it, the two Rust engines aborted with Rust's own message (exit 134),
uncatchable and without running `:>`, and an unbounded program could take the whole
machine. Now the allocator re-reads what the system can still give every 16 MiB requested
and before any request of 16 MiB or more; under the **reserve** a program gets a
`##Memory` that `!?` catches, under half of it a clean stop (`error: out of memory`, exit
1). A cgroup, `ulimit` or `--max-memory` is a second wall, the program's own, with a band of
its own. The reserve, whether swap counts and a ceiling are the administrator's, in
`/etc/zymbol/zymbol.toml` (`%ProgramData%\Zymbol\zymbol.toml`); the user only tightens.
`std/mem` (`available`, `reserve`, `used`, `total`) lets a program decide what to do, under
its own effect, `mem`. In the browser, `##IO`, and a JavaScript `RangeError` is a `##Memory`.

It was attacked, on purpose, on the Raspberry Pi and — at the author's request, beside an
external watchdog — on the x86 workstation. That found GLB-154 (releasing a value nested
millions deep overflowed the stack) and that the kernel keeps `MemAvailable` level by
paging the coldest memory of the whole machine to disk: the swap the system pays during a
spell is now taken out of what is available. Cost, measured with callgrind: ±0.5 % in the
VM, +0.7–0.8 % in the tree-walker. A ledger shared between programs through `/dev/shm`
was built, measured and **rejected by the author** before any commit: control is the
configuration, the guard inside the process and the operating system, never a file other
programs can touch. Eight programs doubling at once can still overshoot the reserve
together; that limit is written in `MEMORY_LIMITS.md` § 4.

**D-36, a file of any size read by parts** (GAP-ZET-002). `io::read_lines(path, from, n)`
gives `(lines, next)` and `io::read_bytes_at(path, from, n)` gives `(bytes, next)`: `from`
counts bytes, `next` is `-1` at the end, nothing stays open between two calls. A 4 GiB CSV
was summed inside a 256 MiB cgroup with an 11 MiB peak, in both Rust engines, with the
rows and sum Python gives. Measuring it found three failures of D-35, fixed the same day:
GLB-156 (reading a file larger than the limit stopped the process inside `!?`; the size is
now asked first), GLB-157 (inside a cgroup the kernel killed the program before the guard
did; the program's own wall keeps a hard margin of two readings) and GLB-158 (`$/` never
raised a pending `##Memory`; an operation that builds millions of values now checks every
1 024). The battery is `zyquality/stress/`, with its groups `files` and `cgroup`.

**On GitHub's runners** (2026-12-17 to 18, at the author's request): the battery runs there
from `.github/workflows/stress.yml` — Linux x86_64 and aarch64 with glibc and musl, macOS arm64,
Windows x86_64 — on throwaway machines with a kernel of their own, so nothing is held back. The
administrator's file holds on every one. It found **GLB-159**: inside a cgroup the guard counted
the dirty page cache of a file just written as room, and the kernel killed the program in every
Linux sample; only clean cache is credited now (`2e8eea4`), and the cgroup group is clean on all
four builds. Windows holds everywhere, its Job Object included. On macOS the system's wall did
not hold (**GLB-160**): the reader now takes out the swap the system pays, hears the kernel's
pressure level and counts the memory compressor's room (D-38), and on 2026-12-19 every macOS
group held with no process killed by the system (run 50481947979).

### Decided here, built in v0.0.13

- **D-32**, `std/proc` (DIS-ZYE-005): start another program and talk to it while it runs,
  by pipes and then through a terminal, under the effect `shell`. The eight questions and
  the answers are `zymbol-design/PROCESSES.md`.
- **D-33**'s alternative: ask the terminal for the kitty keyboard protocol when it announces
  it.

## Part II — What remains before the tag

| | What | State on 2026-12-24 |
|---|---|---|
| CHANGELOG | `[0.0.12]` completed and dated | **done 2026-12-23**: dated 2026-12-24, and what can break a program run in both versions |
| This document | Part I checked against the branch, Verification re-run in a fresh clone | Verification **done 2026-12-23**, in a fresh clone; Part I **read 2026-12-24** against the branch |
| Moved to v0.0.13, undecided | IDEA-001 (`std/ansi`), IDEA-Z004 (`<< :###2 "…"`), GAP-VMJS-001 (`<<` inside a `$^` comparator, in the browser), IDEA-TET-007 (type symbols of `#?` in an expression) | **deferred by the author on 2026-12-21**: none of them blocks this release |
| Installers | `packaging/verify/run-local.sh --scope full`, and a rehearsal of the release workflows from the branch against a draft release | the first **done 2026-12-21** in a fresh clone: 44 of 44 checks. It was red first, for its own question: it expected `zymbol lsp` to end with 0 at the end of its input, and since GLB-155 that is 1 without a `shutdown`; it now asks a whole handshake. The rehearsal was **run 2026-12-22** against a draft, since deleted: the Linux and macOS binaries and the unsigned `.msi` built, their checksums right. Its `.deb` check failed for the order alone — it clones `zyquality` from `main`, where `zyq` is not yet in Python — so `zyquality` is merged before the interpreter; the same `.deb` passed 44 of 44 against the branch |
| D-35 off Linux | run on GitHub's runners: Windows holds, its Job Object and the administrator's file included; macOS's system wall holds since GLB-160 was corrected (D-38); the administrator's file holds on every runner | **done 2026-12-19**, every macOS group with no process killed by the system. Left: the administrator's file on the Raspberry Pi, which needs the author's `sudo` |
| The Cloudflare Worker | `Accept: text/markdown` still answers HTML | the author deploys it (`npx wrangler deploy`) |
| User documents | review markers (`> **Revisado para …`) in 53 documents, and `zymbol.js`'s header log | deferred by the author on 2026-10-31: each is read before it is stamped |
| Manuals | the 51 languages, from the v0.0.11 ones plus this version's changes | **done 2026-12-21**, 18 changes approved by the author; no speaker has reviewed them |
| Sister repositories | merged before publishing — the release reads its workflows from the default branch, and the `.deb` gate clones `zyquality`'s | on the day: the siblings, `zyquality` among them, then the interpreter, then `web` once the release exists (`agents/release_merge.md`) |
| The site | the install page's links and checksums | on the day: they are the final binaries' |

## Verification

```bash
cargo build --release --features db
cargo test --release --features db              # 1211 passed, 0 failed, 5 ignored
cd ../vscode && npm ci                          # the Gate does it: ZyDDT's tmgrammar surface needs it
cd ../zyquality && ./zyq suite                  # all gates pass
```

| Suite | Result |
|-------|--------|
| `zyq consensus` | 753 files × 4 engines (`zytw`, `zyvm`, `zyjs`, `zyjsvm`): **747 agree, 0 diverge**, 6 with too few engines |
| `zyq expect` | 714 goldens via `run`: 714 match, **0 stale**, 0 unchecked · 33 via `check`: 33 match |
| `zyq reject` | 64 forms × 4 engines: **64 refused everywhere**, 0 accepted somewhere |
| `zyq audit` | 753 `.zy` · 747 with goldens · 6 consensus-only · 6 excused for every engine |
| `zyq selftest` | 61 checks, all passed |
| `fmt` | 851 files: 800 PASS, **0 FAIL**, 51 SKIP · P1–P4 all zero |
| `fmtcheck` | 10 LDV applications formatted, **suite unchanged** in every one · 5 pins hold |
| `tui` | 7 cases × 2 engines: 7 agree, 0 diverge |
| `guide` | 263 blocks, 145 tested: **145 PASS**, 0 FAIL |
| `llm` | **90 probes PASS**, 0 FAIL · 27 of 27 rules and bullets of `LLM.md` covered |
| `lsp` | 753 files · 14 disagreements, **0 outside the baseline** |
| `project` | 10 LDV applications: **every golden holds**, `zytw` and `zyvm` agree on every one |
| `addressing` | 24 cells: **24 hold**, 0 do not |
| `messages` | Rust 1 033 · zyjs 611 · nothing new on the shared surface (baseline 240 of 468) |
| `reach` | 708 diagnostics defined in the gated layers: 545 provoked, 163 not — nothing new unprovoked |
| `bench` | 16 PASS, 0 FAIL, 0 NEW |
| `bigbench` | 16 of 16 programs agree with Python; geometric mean Zymbol/Python 0.58 over the 13 that take ≥ 50 cpu-ms in Python |
| `zyddt` | 47 axes, **1 797 cells, all agree, none known**, 198 checked against an oracle that is not ours · 12 pins, all agree · findings: **0 open**, 293 closed |
| `zyddt premises` | 29 declared · 0 with no cell · 7 by review · 1 held elsewhere |
| `cost` | 29 cases: **every ratio within its declared limit**, none KNOWN |
| `course` | the course imports the playground's highlighter; no copy |
| `web` | 25 suites pass · example pool 337 files: 220 agree, **0 diverge** |
| `cargo test` | 1 211 passed, 0 failed, 5 ignored, with `--features db` |

Against the figures v0.0.11 was released with: 31 more corpus files, 7 more refused forms, one
more ZyDDT axis and 29 more cells, 4 more TUI cases.

The instruction set has 174 variants: 172 at the branch's opening, plus `ReadKeyMods`
(D-14) and `ShowCursor` (D-16).

---

*Authorship and use of AI: this document follows the convention of `README.md` § Authorship &
AI Collaboration. Decisions about the language are the author's; the measurements and the
writing are engineering work assisted by Claude Code under the author's direction.*
