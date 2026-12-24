# Zymbol-Lang — Roadmap

> Current status: **v0.0.12 (2026-12-24)** — the first release announced as a **public
> alpha**; its theme is the terminal and text: whole frames inside `>>|`, the modifiers and the
> keys that never arrived, the cursor, `std/text`, bytes as Chars, and one form per direction
> between a character, its code and its digits. Outside the theme, a program can no longer take
> its host down by memory. The plan is `ROADMAP_V0012_ES.md`, the account `IMPL_V0012.md`.
> Validation (measured 2026-12-23 in a fresh clone of the `v0.0.12` branches, `776edd9`):
> **753 corpus files, 747 agreeing, 0 diverging** across all four engines; **1211 unit
> tests**, 0 failed; **1 797 ZyDDT cells**, all agreeing, none KNOWN; **293 findings closed,
> none open**; `zyq suite` reports **all gates pass**. What is still open is listed in
> `ZyDDT/PENDIENTES.md`; `std/proc` (D-32) is decided, to be built in v0.0.13.
>
> Previously: **v0.0.11 (released 2026-11-01)** — an *optimization* release: the register
> VM is the default engine, in the CLI and in the playground through a JavaScript port of it,
> and what each operation costs is measured and brought down — time and memory, against
> Python as the reference and without changing the language. The plan and its progress are
> in `ROADMAP_V0011_ES.md`, the account in `IMPL_V0011.md`.
> At its release (measured 2026-10-31 in a fresh clone of the `v0.0.11` branches, `5a95444`):
> **722 corpus files, 716 agreeing, 0 diverging** across all four engines; **1111 unit
> tests**, 0 failed; **1 768 ZyDDT cells**, all agreeing, none KNOWN; **277 findings closed,
> none open** — the most recent, GLB-151, found by rehearsing the release workflows on
> 2026-10-31; `zyq suite` reports **all gates pass**, with no `cost` case KNOWN.
>
> Previously: **v0.0.10 (released 2026-10-12)** — a *measurement* release: nothing in it was
> planned as a feature, it is what a systematic question finds when it is asked some 1 700
> times of three engines. The design became source (`zymbol-design/PREMISES.md`, 29
> premises, each crossed with its cells), ZyDDT's matrix filed some 200 findings against
> the engines and they are closed, a function sees only its parameters again (MEM-2), a
> condition is a Bool and nothing else, and a performance sweep
> found one shape four times — *a collection with two owners is copied by its first edit* —
> and removed it. See `IMPL_V0010.md`. At its release (measured 2026-10-11): 683 corpus
> files, 677 agreeing, 0 diverging; 1065 unit tests; 1 704 ZyDDT cells, all agreeing.
>
> Previously: **v0.0.9 (released 2026-09-09)** — a *decision* release: rules that existed
> in the prose and in no engine, or in three engines three ways, decided once and enforced
> in all three. The collections (`COLLECTIONS.md`), the dictionary's own notation `#(…)`,
> the withdrawn chained index, `std/time`, the safe integer, and the eleven Windows
> findings. See `IMPL_V009.md` and `WINDOWS_V009.md`.
>
> Previously: **v0.0.8 (released 2026-08-02)** — a *debt* release, scoped by evidence rather
> than by a feature wish list: the design-vs-implementation audit in `MEMORY_MODEL.md`
> (MM-1 … MM-11) plus findings from three validation projects written in Zymbol
> (zy-GO, zy-Serpiente, zyKlingonGalaxy). Highlights: auto-free (destruction at last use,
> both engines), `std/term`, `##!` on `Char`, match or-patterns (`p1 || p2`), Zymbol
> Packages (`.zyp`), and VM module-system parity. See `IMPL_V008.md`.
>
> Previously: **v0.0.7 (released 2026-07-02)** — native stdlib expansion (`std/json`,
> `std/io`, `std/net`, `std/db` via ODBC), typed/validated input (`<< ##.(5,2) "p" var`),
> fail-closed formatter, `DeepSet` VM parity for every `$~` form, the L14/L16
> error-handling fixes, LSP↔check diagnostic parity, and Rust edition 2024
> (see `IMPL_V007.md`).

---

## What's Done

### Core Language (complete)

| Feature | Status |
|---------|--------|
| Variables (`=`) and constants (`:=`) | ✅ |
| All primitive types: Int, Float, String, Char, Bool, Array, Tuple | ✅ |
| Arithmetic, comparison, logical operators | ✅ |
| Compound assignment (`+=`, `-=`, `*=`, `/=`, `%=`, `^=`, `++`, `--`) | ✅ |
| String interpolation in any context | ✅ |
| Output `>>` (multi-item juxtaposition) | ✅ |
| Input `<<` with prompt | ✅ |
| CLI args capture `><` | ✅ |
| Control flow: `?` / `_?` / `_` | ✅ |
| Match `??` (literal, range, comparison `< expr`, ident/containment, list, wildcard) | ✅ |
| Match or-patterns `p1 \|\| p2` (alternatives in one arm, any pattern kind) | ✅ v0.0.8 |
| All loop forms: infinite, while, for-each, range | ✅ |
| Range step and reverse range | ✅ |
| Labeled loops with `@!` / `@>` | ✅ |
| Functions with isolated scope | ✅ |
| Output parameters `<~` (pass by reference) | ✅ |
| Lambdas with implicit and explicit return | ✅ |
| Closures (outer scope capture) | ✅ |
| Higher-order functions: `$>` map, `$|` filter, `$<` reduce | ✅ |
| Pipe operator `\|>` with placeholder `_` | ✅ |
| Arrays: full CRUD + direct index update | ✅ |
| Array positional insert `$+[i]` | ✅ |
| Array positional remove `$-[i]`, range `$-[i..j]` | ✅ |
| Array remove-all `$--`, find-all positions `$??` | ✅ |
| Negative indices `arr[-1]` (tree-walker + VM parity) | ✅ |
| **1-based indexing** — `arr[1]` is first element; index 0 = runtime error | ✅ |
| Sort `$^+` (ascending) / `$^-` (descending), natural + custom comparator | ✅ |
| Destructuring assignment: `[a, b, *rest] = arr`, `(a, b) = t`, `#(name: n) = d` | ✅ |
| Dictionaries `#(k: v)` with `.field` and computed-key `d[k]` access | ✅ v0.0.9 |
| String operators: split, slice, find, insert, remove, replace | ✅ |
| Error handling: `!?` / `:!` / `:>` with typed catch | ✅ |
| Module system: `#` / `#>` / `<#` with aliases | ✅ |
| Data operators: `#|x|`, `x#?`, `#.N|x|`, `#!N|x|`, `c|x|`, `e|x|` | ✅ |
| Base literals and conversions: `0x`, `0b`, `0o`, `0d` | ✅ |
| Shell execution: `<\ cmd \>` (BashExec) and `</ file.zy />` | ✅ |
| Explicit variable lifetime: `\ var` | ✅ |
| Automatic destruction at last use (auto-free, both engines, unobservable) | ✅ v0.0.8 |
| `##!` on `Char` → Unicode code point | ✅ v0.0.8 |
| Zymbol Packages `.zyp` — `zymbol package` / `zymbol run pkg.zyp` | ✅ v0.0.8 |
| A named function sees only its parameters; a lambda inherits its enclosing scope (MEM-2, MEM-6) | ✅ v0.0.10 |
| A condition of `?` / `_?` is a Bool and nothing else (static where the type is known, `##Type` at run time) | ✅ v0.0.10 |
| `##Kind("message")` builds an error; `##Kind(m) =>` reads its message back | ✅ v0.0.10 |
| `##'expr` — an Int code point to its Char, a sibling of `###` and `##.` | ✅ v0.0.10 — removed in v0.0.12 for `\|n\|` (D-24, D-25) |
| A command's exit status is a soft `##IO` that carries it | ✅ v0.0.10 |
| A subscript takes its own arguments: `</ app.zy -L es --list />` | ✅ v0.0.10 |
| A slice written high-to-low builds backwards: `a$[3..1]` → `[30, 20, 10]` | ✅ v0.0.10 |
| The dictionary pattern is written `#(k: v)`, in a loop head too | ✅ v0.0.10 |

### Execution Modes (complete)

| Component | Status | Notes |
|-----------|--------|-------|
| Tree-walker interpreter | ✅ | Default mode, best error messages |
| Scope pool recycling | ✅ | Zero allocation per scope push/pop |
| Tail-call optimization (TCO) | ✅ | Detects `<~ f(same_args)` restart |
| Register VM | ✅ | `--vm` flag. No single speedup factor — 1.4–6× on the microbenchmarks, 11–13× on an alpha-beta search. Quote the workload |
| Flat register stack | ✅ | All frames share one `Vec<Value>`, zero alloc per call |
| `sizeof(Value)` = 16 bytes | ✅ | Via `Rc<T>` heap payloads (was 40 bytes) |
| String pool pre-interning | ✅ | `LoadStr` = O(1) `Rc::clone` |
| Immediate operands | ✅ | `AddIntImm`, `CmpLeImm`, etc. |
| Closures in VM | ✅ | `MakeClosure` + `collect_free_vars()` |

### Tooling (complete)

| Tool | Status |
|------|--------|
| CLI: `run`, `build`, `check`, `fmt`, `repl` | ✅ |
| Interactive REPL with history | ✅ |
| Code formatter | ✅ |
| LSP server (diagnostics, symbols, hover, go-to-def) | ✅ |
| VS Code extension | ✅ |
| Standalone executable builder | ✅ |
| Install script | ✅ |
| `zymbol run --keys` — a full-screen program tested without a terminal | ✅ v0.0.10 |
| `zymbol run --count` — what a program cost, in units a machine does not change | ✅ v0.0.10 |

### Test Coverage (complete)

| Suite | Status |
|-------|--------|
| Unit + integration (`cargo test`) | ✅ 1111 passed, 0 failed, 4 ignored |
| TW/VM consensus (`zyq consensus --engines zytw,zyvm`) | ✅ 708 of 714 agree, 0 diverge (6 excused for every engine by a reason in `corpus.toml`) |
| Three-engine consensus (`zyq consensus`) | ✅ 708 agree, 0 diverge — the browser engine included |
| Golden files (`zyq expect`) | ✅ 677/677 via `run`, **0 stale** · 31/31 via `check` |
| Rejection corpus (`zyq reject`) | ✅ 57 forms, all refused in every engine |
| Formatter property suite (`zyq suite --only fmt`) | ✅ 764 PASS / 48 SKIP / 0 FAIL over 812 files, P1–P4 all zero, no regressions vs. baseline |
| JS mirror parity (`zyq consensus --engines zytw,zyjs`) | ✅ 695 of 714 agree, **0 diverge** — the 19 excused in `corpus.toml` (`std/db`, `<\ cmd \>`, TUI, and the 6 excused for every engine) |
| Benchmark gate | ✅ 16/16 within tolerance, no performance regressions |
| RosettaStone i18n suite (105 languages, in `zyq suite --only web`'s example consensus) | ✅ PASS |

The whole question at once: `cd ../zyquality && ./zyq suite` — **all gates pass** as of
2026-10-25. Three layers that did not exist at v0.0.9 are in it: ZyDDT's matrix (46 axes,
1 765 cells, 194 checked against an implementation that is not ours), the 89 probes behind
`LLM.md`, and the cost gate (25 cases, every ratio within its limit or KNOWN under an open
finding).

---

## Known Gaps (open issues)

These are language features defined in the EBNF spec that are not yet implemented.
They are documented in the manual as known limitations.

### Language

| Gap | Description | Workaround |
|-----|-------------|------------|
| **Match multi-value arms** | `1, 2 => "low"` (one arm, several values) not parsed — `[NI02]` | Or-patterns: `1 \|\| 2 => "low"` (v0.0.8), which also work for non-literal patterns; or list containment `[1, 2] => "low"` (v0.0.4) |
| **Match identifier binding** | `pattern as name` — `[NI03]` — **dismissed 2026-06-12** | Extract the value before the match (the idiom) |
| ~~**`$!!` from lambdas**~~ | **Resolved** — verified 2026-06-12: `$!!` propagates from lambdas identically to named functions (`zyquality/corpus/lambdas/error_propagate_lambda.zy`) | — |
| **`do-while ~>`** | Post-condition loop `[NI01]` — **dismissed 2026-06-12** | Infinite loop with `@!` break at end (the idiom) |
| ~~**Dict / map literal**~~ | **Resolved in v0.0.9** — the dictionary is `#(clave: valor)`: computed keys, insertion, removal, `@ k:d`, `##Key`, and `#()` for the empty one. No new *type* — it is the old named tuple — but it did get **a notation of its own**, and the bare `(a: 1)` is refused: the empty dictionary is what forced it, since `()` cannot be both that and the empty tuple. See `zymbol-design/COLLECTIONS.md` § 5 | — |

> **Dismissed 2026-06-12** (validated with the language author): `do-while ~>` and
> match identifier binding will NOT be implemented. Their workarounds are the
> idiomatic forms, and coining new syntax for them violates the symbolic-minimalism
> rule (SYMBOLS.md → "a new symbol enters the grammar reluctantly").

> **Resolved since this table was first written** (verified against `crates/` + `tests/`):
> module constant access `alias.CONST` (see REFERENCE.md L4), named functions as
> first-class values (`f = myFunc`) and as HOF references (`arr$> myFunc`)
> (`zyquality/corpus/analysis/p0a_named_fn_firstclass.zy`, GAP-Z009), and `><` CLI-args capture
> in VM mode (`LoadCliArgs`). Match guard patterns `_?` were **removed**, not added
> (EBNF `[D03]`/`[R05]`).

### Static Analyzer False Positives

| Warning | Cause |
|---------|-------|
| `unused variable` for interpolation `"{x}"` | Analyzer does not track string interpolation usage |
| `unused variable` for BashExec `<\ {x} \>` | Analyzer does not track BashExec variable usage |
| `arithmetic on non-numeric` for string `/` split | Analyzer cannot distinguish `/` operators by context |
| ~~`type mismatch` for `arr[i] = val`~~ | **Moot since v0.0.9** — indexed assignment was withdrawn, so there is nothing to model: the form is refused in all three engines |

### Auto-free debt — inherited from v0.0.8; the first closed 2026-10-19, the second left by recommendation

> **2026-10-20:** ZYVM-022 is **fixed** (2026-10-19, group 3 of the v0.0.11 closing plan in
> `ROADMAP_V0011_ES.md`: release at statement end only what can be a collection). `autofree/call-result`
> in `zyquality/cost` passes at 0.96 on the VM and 0.99 on the tree-walker, no longer KNOWN. The
> text below is the state as of 2026-10-11, kept because it is the reason the fix was asked for.

Both were recorded in `IMPL_V008.md` § B as "known and accepted, not regressions", with
the note that they *should be decided explicitly before v0.0.9 rather than inherited
silently*. That deadline has now passed three times — v0.0.9, v0.0.10, and the ROADMAP
that took them over — and neither is decided. What v0.0.10 changed is that the first now
has a number, a finding and a case that watches it: a debt whose deadline passed inside a
released plan is a debt nobody is looking at, and this one was written in two plans with
no finding and no cell.

| Debt | What it costs | Shape of the fix |
|------|---------------|------------------|
| **VM expression temporaries** (ZYVM-022, in `ZyDDT/HALLAZGOS/zyvm.md`) | `emit_auto_free` clears the *named* variable's register; the value a call returns and the caller uses once is left in a temporary register until something reuses it. Two such calls in sequence cost **1.79× one** in the VM (2.05 net of an empty process) against 1.00 in the tree-walker. Named variables (1.00) and a `$` expression used as a value (0.98) do not have it, and the VM still uses about six times less memory per array (38 MB against 236 MB for 2 000 000 integers): what is smaller is the *relative* win. `ZYMBOL_POISON_TEMPS=1`, which overwrites a temporary when its statement ends, brings the ratio to 0.96 — the register is the cause, and clearing every temporary at statement end costs +7.7 % to +9.1 % VM steps | Release at the temporary's last read (a change to the register allocator, not to the analysis), or clear at statement end only what can be an aggregate. Held by `autofree/call-result` in `zyquality/cost`, declared KNOWN until the author decides |
| **Flat regions only** | A variable created inside a nested block, loop body or lambda body is attributed to the enclosing statement and freed there — correct, but later than necessary in long loop bodies | Extending regions into blocks needs the analysis to model block lifetimes, which is exactly the complexity the current design avoids. **Standing recommendation: leave it, and write the reason into `last_use.rs`** so the next reader does not rediscover it as a bug |

---

## Next Steps

### Near Term

#### Fix known language gaps

- **Match multi-value arms**: extend parser to accept `val1, val2 => expr` arm syntax
- ~~Match identifier binding~~ — dismissed 2026-06-12 (see gaps table above)

#### Multiple returns and out-parameters — decided 2026-08-15

Five decisions taken together, after an audit found that the two mechanisms for getting
several values out of a function were both fully implemented, both documented only in part,
and consequently almost unused: `(a, b) = f()` appears in 2 corpus files against 9 using
`[a, b] = f()`, and **no `.zy` in the workspace declares a `<~` parameter at all**. The
documentation tables were corrected on the same date (REFERENCE.md §21, IMPLEMENTATION.md
feature table, SYMBOLS.md §16); the five items below are behavioral and still open.

| # | Decision | Tracked as | Status |
|---|----------|------------|--------|
| 1 | The destructuring pattern is **typed**: `[ … ]` takes an array, `( … )` takes a tuple | REFERENCE.md L32 | ✅ every engine |
| 2 | The last name **absorbs the remainder** (`##_` when nothing remains); destructuring never fails on length | REFERENCE.md L33 | ✅ every engine |
| 3 | A non-assignable expression in a `<~` slot is a **semantic error** | REFERENCE.md L34 | ✅ `zytw` `zyvm` `zyjs` — every engine that exists |
| 4 | ~~`zyml` implements `~`~~, and the corpus starts covering both marks | REFERENCE.md L35 | ✅ (`zyml` retired 2026-08-17) |
| 5 | `<~` becomes **visible at the call site**: `f(x<~)`, required, qualified calls included | REFERENCE.md L36 | ✅ `zytw` `zyvm` `zyjs` — every engine that exists |

**Decision 2 — absorption, chosen over strict arity.** The first form of this decision was
the opposite (an unequal length is an error, a tail discarded only via `*rest`). It was
replaced on the same day: destructuring never fails on length, and the last name of the
pattern takes whatever is left over, or `##_` when nothing is. The cost is accepted rather
than unnoticed — the last binding's type is then decided at run time by the length of the
value, so a function that grows a return value keeps its old call sites compiling while that
variable turns from scalar to collection. L33 records the trade in full; the Clippy-style
lint below, not the type checker, is where it gets flagged.

**Decision 2's two sub-questions were closed on the same day.** A single-name pattern
absorbs like any other (`[solo] = [1,2,3]` now binds the whole array — the rule has no
special cases), and **no new discard syntax was added**: absorption already puts every value
under some name, and dropping one is the programmer's own act, spelled `_something` or
`\name`. `_` keeps exactly the meaning it had.

**Decision 5 — `<~` at the call site.** Settled on 2026-08-15 and implemented the same day:
the mark is **required** wherever the callee declares an output parameter, and marking an
argument the callee does not declare is an error too. Optional would have meant absent from
exactly the call sites nobody revisited; requiring it is what keeps the annotation and the
signature from drifting apart. The rule is the same for `m::f(x<~)`. See REFERENCE.md L36
for what it cost — a table beside `module_arities`, and nine corpus files that were
modifying their caller's variables without saying so.

**Migration is a linter's job, not a rewrite.** `serpiente/` receives tuple returns with
`[ … ]` 35 times and would read better with out-parameters
(`tick_comida(comio, serpiente, AN, AL, semilla<~, comida<~, fruta<~)` replaces a
three-value tuple plus its destructuring). Those call sites are **not** to be migrated by
hand ahead of the language work: decisions 1 and 2 make the wrong ones fail to compile, and
the planned Clippy-style lint pass is what proposes the out-parameter form where it applies.

#### ~~Fix static analyzer false positives~~ Resolved

Verified 2026-06-12: variables used only inside string interpolation or BashExec
no longer warn (regression test: `zyquality/corpus/errors/semantic/no_false_positive_unused.zy`).
- Distinguish string split `/` from arithmetic `/` in type checker
- ~~Model `arr[i] = val` as a mutation~~ — moot: the form was withdrawn in v0.0.9

#### ~~VM completeness~~ Reached in v0.0.8

Both bullets that used to live here were stale, and an unqualified "not at parity" line is
worse than no line: it sends projects to the tree-walker by default, which is exactly what
zy-GO did before HLZ-008 was found.

- ~~**Module system in VM**~~ — HLZ-008, HLZ-009, HLZ-010, MM-10 and MM-11 closed the known
  divergences. The TW/VM consensus reports **708 of 714** corpus files byte-identical under
  both engines (2026-10-25), `zyquality/corpus/modules_scope/` included. **No corpus file
  carries an in-file skip marker**: `@vm-skip` was retired along with the four other
  exclusion mechanisms `zyquality/corpus.toml` replaced, and every exclusion now names the
  engine, the tag and the reason in that one file.
- ~~**Format expressions in VM**~~ — already done, and that line's syntax predated v0.0.6.
  Verified on the v0.0.8 binary, TW == VM for `#,|x|` → `12,345.678`, `#^|x|` →
  `1.2345678e4`, `#^.3|x|` → `1.235e4`, `#,.2|x|` → `12,345.68`. `compile_format`
  (`crates/zymbol-compiler/src/lib.rs`) emits `FmtThousands`/`FmtScientific` with both
  precision kinds.
- CLI args capture (`><`) also has parity, despite older tables marking it VM-unsupported.

The VM-side memory debt that used to be listed here — the value a call returns surviving in a
temporary register until something reused it (ZYVM-022, 1.79× in the VM against 1.00 in the
tree-walker on 2026-10-11) — was fixed on 2026-10-19 and is held by `autofree/call-result`
(0.96). See § "Auto-free debt" above, and [IMPL_V008.md](IMPL_V008.md) § B for where it began.

### Medium Term

#### Bytecode File Format (`.zyb`)

> **Dismissed by the author on 2026-11-22** (v0.0.12, decision D-06; it had been deferred
> twice, from v0.0.11 stage 3.3). Measured on 2026-10-20 (`ROADMAP_V0011_ES.md` § 3.3): the
> most a `.zyb` can save is what separates `zymbol run x.zy` from the executable of
> `zymbol build --release`, which already carries the bytecode and starts without the front
> end — 1 to 15 ms on GO's and Chaturanga's tests. As the oracle of the browser VM it is not
> needed either: `web/zymbol_vm/tests/compile_diff.mjs` already proves `zymbol_vm.js`'s
> bytecode identical to Rust's. Reopen it if an engine that only executes, with no front end,
> is ever asked for. The text below is the proposal as it stood, kept as the reason.

Introduce a first-class bytecode format so compiled programs can be distributed and
executed independently of the source code and compilation pipeline.

**Architecture:**
```
file.zy  ──►  zymbol compile file.zy -o file.zyb   ──►  file.zyb
                                                           │
                                         ┌─────────────────┴──────────────────┐
                                         ▼                                     ▼
                               zymbol run --vm file.zyb              standalone binary
                               (skip lex/parse/compile,              (embed .zyb bytes
                                detect .zyb by extension)             + minimal VM stub)
```

**Implementation steps:**

1. **Serde on `zymbol-bytecode`** — add `Serialize`/`Deserialize` to `CompiledProgram`
   and all its types. Use `bincode` or `postcard` for a compact binary format.

2. **`zymbol compile` subcommand** — new CLI command that runs lex → parse → compile
   and writes the result as `file.zyb`.

3. **`zymbol run --vm file.zyb`** — detect `.zyb` extension, deserialize directly into
   `CompiledProgram`, skip lex/parse/compile entirely.

4. **Standalone refactor** — `zymbol build` compiles to bytecode at build time and
   embeds the `.zyb` bytes in the binary. The generated executable only links
   `zymbol-bytecode` + `zymbol-vm`, dropping lexer/parser/AST/compiler from the
   standalone. Reduces dead weight and improves startup time.

This is also the foundation for the future LLVM backend — `.zyb` becomes the
intermediate representation handed off to the native code compiler.

- **Bytecode disk cache (`.zyc` files)**
  Serialize `CompiledProgram` to disk with `bincode`. On re-run, check hash and skip
  compilation if source unchanged. Target: startup 15–40ms → ~2ms.

- **Recursion performance in VM**
  Root cause: frame allocation cost on deep call stacks. Strategy: pre-allocate frame
  pool, reduce `Box` allocations in `FrameInfo`.

- **DCE (Dead Code Elimination) improvements**
  Sprint 5I added a basic DCE pass. Extend to eliminate unused variables across
  function boundaries and in HOF chains.

#### Language extensions

- **Array type inference relaxation**: allow mixed-type arrays with dynamic dispatch
  (currently requires homogeneous element types)

### Long Term

#### JIT Compilation (Cranelift backend)

Planned as Sprint 5E in the VM perf roadmap. Use `cranelift-jit` to compile hot
functions to native code at runtime. Target: maximum throughput on all benchmarks,
including recursion.

Architecture:
```
CompiledProgram
    │
    ├── Cold path  →  VM interpreter (current)
    └── Hot path   →  Cranelift JIT → native code
```

#### LLVM Backend

Ahead-of-time compilation to native executables via LLVM. Target: use cases requiring
maximum performance or deployment without the Zymbol runtime.

#### Standard Library

Built-in modules accessible via `<#`:

| Module | Description | Status |
|--------|-------------|--------|
| `std/math` | `sqrt exp ln log pow sin cos abs max min floor ceil round` + `PI E` | ✅ v0.0.6 |
| `std/random` | `entero rango peso_f64` (xoshiro256++) | ✅ v0.0.6 |
| `std/io` | `read write append exists delete list mkdir` — soft `##IO` errors | ✅ v0.0.7 |
| `std/json` | `decode decode_map encode` — JSON object ↔ **dictionary** `#(…)`, soft `##Parse` errors | ✅ v0.0.7 |
| `std/net` | `get post post_json head` (sync, optional headers arg) — soft `##Network` errors | ✅ v0.0.7 |
| `std/db` | Vendor-neutral DB access via ODBC (connect/exec/query/tx/savepoints) — soft `##DB` errors | ✅ v0.0.7 |
| `std/term` | `width pad_left pad_right center truncate` — display width in terminal **columns** (CJK/emoji count as 2), measured over grapheme clusters | ✅ v0.0.8 |
| `std/env` | Environment variables, OS info | **dropped v0.0.7** — redundant: `<\ "printenv KEY" \>`, `><` (see `IMPL_V007.md`) |
| `std/string` | Advanced string utilities | planned |
| `std/time` | `now today parts of format add diff` — instants in milliseconds, the civil calendar, zones (`UTC`/`local`/`±HHMM`), calendar arithmetic — soft `##Time` errors | ✅ v0.0.9 |

#### Package Manager

**First step shipped in v0.0.8**: `.zyp` archives (`zymbol package` / `zymbol run pkg.zyp`)
give distribution a format, a manifest (`zyp.toml`), a transitive-dependency closure and an
engine-version requirement. The `zymbol-package` crate was deliberately kept free of
`zymbol-interpreter`/`zymbol-vm`/`zymbol-compiler` so a package manager (or the LSP) can
depend on it without dragging in the whole runtime.

What a package manager still needs on top:

- `zymbol add user/package` — install from GitHub
- Remote module resolution and a dependency graph *between* packages (today's closure is
  intra-package only: it traces `.zy` imports inside one source tree)
- Semantic versioning of dependencies (`package.engine` already models the interpreter
  requirement; nothing models package-to-package requirements yet)
- Non-`.zy` assets. Today a script that reads a data file (CSV, JSON config) via `std/io`
  has no way to declare it as a dependency — the manifest schema wants an
  `include = ["data/**/*.json"]` glob list (tracked as a `TODO` in `zymbol-package`)

#### Language Server Improvements

- Completion (autocomplete for variables, functions, module exports)
- Rename symbol across files
- Find all references
- Inlay hints (type annotations on hover)

---

## Performance Targets

Measured 2026-09-07 by the benchmark gate (median of 5 runs), which reports
**16/16 within tolerance, no regressions**:

| Benchmark | Tree-walker | VM | VM (target) |
|-----------|:-----------:|:--:|:-----------:|
| Stress | 236ms | **101ms** | <60ms |
| Match | 182ms | **67ms** | <50ms |
| Collections | 72ms | **58ms** | <30ms |
| Strings | 92ms | **73ms** | <25ms |
| Recursion | 1648ms | **271ms** | <200ms |
| Index read | 140ms | **96ms** | — |

Recursion and strings are the remaining performance targets; both are addressed by the
Cranelift JIT milestone. These are gate timings on one machine, not the isolated
microbenchmark numbers in `README.md` § Performance — a gate measures against its own
recorded baseline, which is what makes a regression visible.

---

## v0.0.6 Roadmap — Refinement & Scientific Stdlib

> **Focus:** polish of existing features + stdlib foundation for scientific computing.
> Primary drivers: general depuration + **Zofía** (first scientific computing project
> in Zymbol — tensors, neural networks, transformer encoder from scratch).
> Zofía's `HALLAZGOS.md` is the living gap tracker that feeds this milestone.
> No new syntax in core language — improvements are additive.

### Depuration (polish)

| Item | Area | Description |
|------|------|-------------|
| Error suggestions | Diagnostics | `"undefined 'funciom'"` → `help: did you mean 'funcion'?` |
| `zymbol check` exit code | CLI | Non-zero exit on warnings — enables CI pipelines |
| REPL persistent history | REPL | Persist `~/.zymbol_history` across sessions |
| `--quiet` flag | CLI | Suppress startup banner — clean output in scripts |
| `--time` flag | CLI | Print execution time — `zymbol run --time file.zy` |
| `--no-color` flag | CLI | Disable ANSI output — for piped output / log files |
| LSP module completion | LSP | Autocomplete module names in `<#` and `alias::` calls |
| VM: remaining parity | VM | Cover the 5% gaps exposed by Zofía's tensor operations |

### New Features (driven by Zofía HALLAZGOS)

#### ✅ `std/math` — mathematical functions  ← GAP-Z001, GAP-Z002  **[DONE]**

Shipped in v0.0.6. Names follow the international standard (C / Python / Rust).
For localized names use the i18n three-layer pattern — re-export under the
target language's names (see `Zofia/modulos/matematica_std.zy` for the Spanish adapter).

```zymbol
<# std/math => mat

mat::sqrt(x)          -- raíz cuadrada
mat::exp(x)           -- e^x
mat::ln(x)            -- logaritmo natural
mat::log(x)           -- logaritmo natural (alias)
mat::log(x, base)     -- logaritmo en base arbitraria
mat::pow(base, exp)   -- base^exp  (Float)
mat::sin(x)           -- seno (radianes)
mat::cos(x)           -- coseno (radianes)
mat::abs(x)           -- |x|  (Int→Int, Float→Float)
mat::max(a, b)        -- máximo escalar
mat::min(a, b)        -- mínimo escalar
mat::floor(x)         -- entero inferior
mat::ceil(x)          -- entero superior
mat::round(x)         -- redondeo al más cercano
mat.PI                -- 3.141592653589793
mat.E                 -- 2.718281828459045
```

- **Int → Float promotion:** `mat::sqrt(4)` → `2.0` — all functions accept `###`.
- **Implementation:** `crates/zymbol-interpreter/src/stdlib/math.rs` — thin Rust
  wrappers over `f64` stdlib methods. `enum FunctionDef::Native` dispatch. No new syntax.
- **Tests:** `interpreter/tests/stdlib/stdlib_math_*.zy` (6 test files, all passing).

#### ✅ `std/random` — pseudo-random number generation  ← GAP-Z003  **[DONE]**

Shipped in v0.0.6. Uses xoshiro256++ with thread-local state, auto-seeded from
`SystemTime` on first call. No seed object needed from Zymbol's perspective.

```zymbol
<# std/random => rnd

rnd::entero(min, max)  -- Int en [min, max]  (uniforme)
rnd::rango(n)          -- Int en [0, n-1]    (uniforme)
rnd::peso_f64()        -- Float en [-0.1, 0.1]  (inicialización de pesos NN)
```

- **Implementation:** `crates/zymbol-interpreter/src/stdlib/random.rs`.
- **Tests:** `interpreter/tests/stdlib/stdlib_random_*.zy` (3 test files, all passing).

#### Float formatting in `>>`  ← GAP-Z004, IDEA-Z002

Zofía's tensor printer outputs `0.3333333333333333` — unreadable for
educational output. A format modifier on `>>`:

```zymbol
>> x :#4    -- 4 decimal places: "0.3333"
>> x :#2e   -- scientific notation 2 dec: "3.33e-01"
>> x :#0    -- integer truncation: "0"
```

Applies only to numeric values. Ignored for strings/booleans/etc.

#### ~~`$@` functional map operator~~  ← IDEA-Z003  **[DISCARDED]**

Redundant with the existing `$>` map operator, which already covers every
use case identified in Zofía:

```zymbol
resultado = vec$> relu_escalar          -- referencia a función nombrada
resultado = vec$> (v -> mat::exp(v))    -- lambda inline
exps      = vec$> (v -> mat::exp(v))    -- softmax step 1
```

Adding `$@` would be duplicate syntax with no benefit. Discarded.

#### Typed input constraints  ← IDEA-Z004

Restrict `<<` at the operator level — invalid characters rejected on keypress,
no manual validation code needed. Uses existing Zymbol type symbols (no English
letters — language-agnostic):

```zymbol
<< :###4    "Capas (1–99): "      -- integer, up to 4 digits
<< :+###4   "Dimensión: "         -- positive integer, up to 4 digits
<< :+##.4   "Tasa aprendizaje: "  -- positive decimal, up to 4 decimal places
<< :##"30   "Etiqueta: "          -- text, max 30 chars
```

### Zofía integration checkpoints

| Zofía Phase | Unblocked by | Estado |
|-------------|-------------|--------|
| Fase 1 — tensor | Depuration items (float format) | pendiente |
| Fase 2 — grad | No new Zymbol features needed | pendiente |
| Fase 3 — activacion | `std/math` (`exp`, `log`) | ✅ desbloqueado |
| Fase 4 — atencion | `std/math` (`sqrt`) | ✅ desbloqueado |
| Fase 5 — transformador | `std/math` (`sin`, `cos`, `pow`) + `std/random` (`peso_f64`) | ✅ desbloqueado |

---

## Version History

| Version | Milestone | Description |
|---------|-----------|-------------|
| Sprint 1–3 | Foundation | Lexer, parser, AST, basic interpreter |
| Sprint 4A–4B | Register VM | `zymbol-bytecode`, `zymbol-compiler`, `zymbol-vm` |
| Sprint 4C | E2E coverage | 88/88 tests passing |
| Sprint 4D–4H | VM Parity | 99/99 vm_compare PASS |
| Sprint 5B–5C | VM performance | Flat register stack, scope pool recycling |
| Sprint 5D–5D+ | VM memory | `sizeof(Value)` 40→16 bytes, string pool, slim frames |
| Sprint 5I | Language complete | Indexed assign, comma concat, guard patterns, range step, BaseConvert, labeled loops |
| v0.0.2 | Collection API + destructuring | `$+[i]` `$-` `$--` `$-[i]` `$-[i..j]` `$??` `$^+` `$^-`, negative indices normalized, destructuring assignment |
| v0.0.3 | i18n + safe access | Unicode grapheme clusters, safe access `?.`, null coalescing |
| v0.0.4 | Module system + REPL | Full module import/export, circular import detection, REPL improvements |
| v0.0.5 | TUI + VM parity | `>>|` `>>~` `>>!` `>>?` `<<\|` `@~`, `$*` string repeat, tuple equality VM, LSP `<<\|` fix, text styles `>>~(,,BKS,fg,bg)` |
| **v0.0.6** | **Refinement + Scientific Stdlib** | `std/math` (sqrt/exp/ln/log/pow/sin/cos/abs/max/min/floor/ceil/round + PI/E), `std/random` (xoshiro256++), stdlib infrastructure (`enum FunctionDef`, `load_stdlib_module`, semantic suppression), 9 stdlib tests — **driven by Zofía**; float formatting + typed input pending |
| **v0.0.7** | **Native stdlib** | `std/json`, `std/io`, `std/net`, `std/db` (ODBC), typed and validated input, fail-closed formatter, `DeepSet` VM parity for every `$~` form, LSP↔check diagnostic parity, Rust edition 2024 |
| **v0.0.8** | **Debt** | Auto-free (destruction at last use), `std/term`, `##!` on `Char`, match or-patterns, Zymbol Packages (`.zyp`), VM module-system parity, the design-vs-implementation audit (MM-1 … MM-11) |
| **v0.0.9** | **Decisions** | The collections (`COLLECTIONS.md`), the dictionary `#(k: v)`, the withdrawn chained index, `std/time`, the safe integer, the eleven Windows findings |
| **v0.0.10** | **Measurement** | `PREMISES.md` as source, ZyDDT's matrix (46 axes, 1 704 cells), MEM-2 isolation restored, a condition is a Bool, `##Kind("…")`, `##'expr`, `--keys`, `--count`, edits that happen in place |
