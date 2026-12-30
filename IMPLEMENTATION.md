# Zymbol-Lang — Implementation Notes

Internal reference for contributors and tooling authors: EBNF grammar, feature coverage, and execution model details.

**Interpreter version**: v0.0.11

See also: [GUIDE.md](GUIDE.md) — language guide for users  
See also: [REFERENCE.md](REFERENCE.md) — limitations and symbol table

---

## Execution Model

Zymbol has two execution strategies that produce identical output for all supported features.

| Mode | Invocation | Description |
|------|-----------|-------------|
| Tree-walker | `zymbol run --tw file.zy` | Walks the AST directly. Supports all language features. The default until v0.0.11, and the REPL's only engine. |
| Register VM | `zymbol run file.zy` | The default since v0.0.11 (`--vm` is still accepted). Compiles to bytecode first, then executes. Faster by a factor that depends on the workload — 1.4–6× on the microbenchmarks, 11–13× on an alpha-beta search; quote the workload, never a single number, and re-measure rather than copy one (ARCHITECTURE.md — that search read 42–46× until the tree-walker stopped copying aggregates it had no reason to copy). Module system support reached parity with the tree-walker in v0.0.8 (see REFERENCE.md L23 and `tests/scripts/vm_compare.sh` → `zyq consensus --engines zytw,zyvm`, 708/714 agreeing with 0 divergences as of 2026-10-25). Argument-count mismatches are rejected by semantic analysis before either engine starts; the compiler's own call-site check is a backstop for API callers that skip that analysis (REFERENCE.md L28). Default engine for `.zyp` packages. |

All examples in GUIDE.md are verified against both modes. A feature listed as "TW only" in the coverage table below is not yet supported by the VM.

---

## Table of Contents

23. [EBNF Coverage Status](#23-ebnf-coverage-status)
A. [Normative EBNF Grammar](#appendix-a-normative-ebnf-grammar)

---

## 23. EBNF Coverage Status

The authoritative formal grammar is in [`zymbol-lang.ebnf`](zymbol-lang.ebnf) and reproduced in full in [Appendix A](#appendix-a-normative-ebnf-grammar). The table below summarizes implementation status per feature.

> **What "parity" means**: every parity test exercises features marked ✅|✅ and produces identical output in both tree-walker and VM. Tests for features marked ⚠ (VM unsupported) or `—` (VM not applicable) run against the tree-walker only and are not part of the parity count. The authoritative count comes from `zyq consensus --engines zytw,zyvm` in `zyquality/` (`bash tests/scripts/vm_compare.sh` is now a wrapper over it): 666 corpus files, **660 agreeing and 0 diverging** as of 2026-09-07, the remaining 6 excused for every engine by a declared reason in `corpus.toml`. The corpus itself lives in `zyquality/corpus/`, not in `interpreter/tests/`.
>
> **Legend**: ✅ fully supported · ⚠ tree-walker only · ❌ not implemented · `—` not applicable to this mode

| Feature | Tree-walker | VM | Notes |
|---------|:-----------:|:--:|-------|
| Variables / constants | ✅ | ✅ | |
| Primitive types | ✅ | ✅ | |
| String interpolation (any context) | ✅ | ✅ | Sprint 5I |
| Multi-item output `>>` | ✅ | ✅ | All expression types valid |
| Input with prompt | ✅ | ✅ | |
| Arithmetic / comparison / logical | ✅ | ✅ | |
| Compound assignment operators | ✅ | ✅ | |
| if / else-if / else | ✅ | ✅ | |
| match (literal, range, wildcard) | ✅ | ✅ | |
| match comparison pattern `< expr` | ✅ | ✅ | v0.0.4 |
| match ident pattern (scalar/array) | ✅ | ✅ | v0.0.4 |
| match list pattern `[a, b, _]` (structural) | ✅ | ✅ | v0.0.3 |
| match list pattern `[v1, v2]` (containment) | ✅ | ✅ | v0.0.4 |
| match or-pattern `p1 \|\| p2` (alternatives) | ✅ | ✅ | v0.0.8 |
| match identifier binding | ❌ | ❌ | **Dismissed 2026-06-12** — bind before the match (idiom) |
| Loops (all types) | ✅ | ✅ | |
| Range with step and reverse | ✅ | ✅ | Sprint 5I |
| Labeled loops | ✅ | ✅ | Sprint 5I |
| Functions + output params | ✅ | ✅ | |
| Lambdas / closures | ✅ | ✅ | |
| Arrays (full CRUD) | ✅ | ✅ | |
| ~~`arr[i] = val`~~ (direct update) | ❌ | ❌ | **Withdrawn in v0.0.9.** `=` gives a value to a NAME; reaching inside a structure is `$~`. Refused in all three engines; the migration was 107 sites and every golden held |
| ~~`arr[i] += val`~~ (compound indexed update) | ❌ | ❌ | **Withdrawn in v0.0.9 with the plain form.** All seven operators (`=` `+=` `-=` `*=` `/=` `%=` `^=`) are refused at the same site (`zymbol-parser/src/variables.rs:87`) — the rule is about `=` reaching inside a structure, and a compound `=` reaches the same way. Use `arr[i]$~ (arr[i] + val)` |
| `arr[i>j]` scalar deep access | ✅ | ✅ | v0.0.4 |
| `arr[p;q]` flat extraction | ✅ | ✅ | v0.0.4 |
| `arr[[g];[g]]` structured extraction | ✅ | ✅ | v0.0.4 |
| `arr[i>r1..r2]` range on last step | ✅ | ✅ | v0.0.4 |
| `arr[r1..r2>j]` range fan-out | ✅ | ✅ | v0.0.4 |
| Computed nav atoms `(expr)` | ✅ | ✅ | v0.0.4 |
| Negative nav indices `-1` | ✅ | ✅ | v0.0.4 |
| Tuple immutability (`t[i]=val` → runtime error) | ✅ | ✅ | |
| Dictionaries `#(k: v)` | ✅ | ✅ | v0.0.9 gave them a notation of their own; the bare `(a: 1)` is refused |
| HOF: map / filter / reduce | ✅ | ✅ | |
| Pipe `\|>` | ✅ | ✅ | |
| Error handling (full) | ✅ | ✅ | |
| Typed catch `:! ##Type` | ✅ | ✅ | |
| Modules (functions via `::`) | ✅ | ✅ | |
| Modules (constants via `.`) | ✅ | ✅ | Fixed in v0.0.4 (~~L3~~) |
| Advanced string operators (`$+`, `$-`, `$~~`, `$??`) | ✅ | ✅ | |
| Tuple `$+` append | ✅ | ✅ | Fixed v0.0.4 audit: `ArrayPush` extended to handle `Value::Tuple` |
| String split `$/` | ✅ | ✅ | Corrected v0.0.4 audit — was incorrectly marked ⚠ |
| String build `$++` | ✅ | ✅ | Corrected v0.0.4 audit — was incorrectly marked ⚠ |
| Numeric eval `#\|x\|` (ASCII + Unicode) | ✅ | ✅ | Unicode normalization via digit_blocks |
| Type metadata `x#?` | ✅ | ✅ | |
| Precision `#.N` / `#!N` | ✅ | ✅ | |
| Casts `##.` / `###` / `##!` / `##'` | ✅ | ✅ | Corrected v0.0.4 audit — was incorrectly marked ⚠; `##'` (Int → Char) added v0.0.10, GLB-109 |
| Format `#,\|x\|` / `#^\|x\|` | ✅ | ✅ | Corrected v0.0.4 audit — was incorrectly marked ⚠ |
| Base literals / conversions | ✅ | ✅ | |
| BashExec / Execute script | ✅ | ✅ | |
| CLI args capture `><` | ✅ | ✅ | VM support added (`LoadCliArgs`) |
| Negative array indices | ✅ | ✅ | `arr[-1]` normalized in both modes (v0.0.2) |
| Destructuring assignment | ✅ | ✅ | Three patterns, all v0.0.2: `[a, b] = arr` (array), `(a, b) = t` (positional tuple), `#(name: n) = d` (dictionary). `_` discards a position in **both** the array and the tuple pattern (v0.0.9 — it was array-only) |
| For-each with a pattern `@ (k, v):x` | ✅ | ✅ | v0.0.9 — the same pattern language in the loop head; on a dictionary it hands over `(clave, valor)` pairs, while `@ k:d` yields keys |
| Named functions as first-class values | ✅ | ✅ | Fixed v0.0.4 audit: identifier → `MakeFunc`. Outer-scope captures work in the VM too (verified 2026-08-17: `base = 10` / `adder(n) { <~ n + base }` / `f = adder` gives 15 in both engines, and stays 15 after `base = 99`) |
| `$!` error check | ✅ | ✅ | Fixed v0.0.4 audit: `Value::Error` variant + real `IsError` check |
| `$!!` error propagation | ✅ | ✅ | Fixed v0.0.4 audit: `Expr::ErrorPropagate` compiled (IsError + branch + Return) |
| Times loop `@ N { }` | ✅ | ✅ | Int condition evaluated once → repeat exactly N times |
| Hot definition `x°` / `°x` | ✅ | ✅ | v0.0.5 — auto-init to neutral value, loop-scope anchoring |
| TUI primitives (`@~` `>>!` `>>?` `>>~` `<<\|` `<<\|?` `>>\|`) | ✅ | ✅ | v0.0.5; raw-mode ops require a TTY |
| String repeat `$*` | ✅ | ✅ | v0.0.5 |
| FatArrow `=>` (match arms, import alias, export rename) | ✅ | ✅ | v0.0.6 breaking change — replaced `:` / `<=` |
| Deep functional update `arr[i>j]$~ val` | ✅ | ✅ | v0.0.7 — `DeepSet` instruction; all `$~` forms (incl. positional tuples) route through it |
| Dictionary update `d["k"]$~ val` | ✅ | ✅ | v0.0.6; v0.0.9 **adds** the key when absent, and the positional form `d[i]$~` was withdrawn |
| Dictionary read by computed key `d[k]` | ✅ | ✅ | v0.0.9 — it was `array index must be Int, got String` before, which made the thing a record rather than a dictionary |
| Dictionary key ops `d$? "k"` / `d$-["k"]` / `@ k:d` | ✅ | ✅ | v0.0.9 — ask, remove, walk. Absent key raises `##Key` |
| Declared-mixed array `#[…]` | ✅ | ✅ | v0.0.9 — same type as `[…]`; `[…]` is checked, `#[…]` is not, and a homogeneous `#[…]` warns. `#?` answers `##[` when the array HOLDS more than one type and `##]` when it does not — read from the value, not from the literal |
| Edit `$` as a statement | ✅ | ✅ | v0.0.9 — the rule of the result: result used → builds, result discarded → modifies in place. Replaces the withdrawn `arr[i] = v` |
| `<<` input (prompt, numeric cast) in VM | ✅ | ✅ | v0.0.6 (`ReadLine` instruction) |
| Typed/validated input `<< ##.(T,D) "p" var` | ✅ | ✅ | v0.0.7 — re-prompts until valid; `##.` `###` `##"` `##'` typespecs |
| `std/math`, `std/random` | ✅ | ✅ | v0.0.6 — native stdlib via `<# std/<name> => alias` |
| `std/json`, `std/io`, `std/net` | ✅ | ✅ | v0.0.7 — soft `##Parse`/`##IO`/`##Network` errors |
| `std/db` (ODBC, vendor-neutral) | ✅ | ✅ | v0.0.7 — soft `##DB` errors; builtin ids 500–514 |
| `std/proc` (another program, over pipes) | ✅ | ✅ | v0.0.13 — soft `##IO` errors; builtin ids 1100–1106; the browser engines refuse the import |
| `std/web` (a web service, HTTP/1.1) | ✅ | ✅ | v0.0.13 — soft `##Network` errors; builtin ids 1200–1206; the browser engines refuse the import |
| `net::request`, `net::request_bytes` | ✅ | ✅ | v0.0.13 — builtin ids 405–406; in the browser engines too |
| `std/random` seed `random::semilla(n)` | ✅ | ✅ | v0.0.11 — the same seed gives the same sequence in all three engines (AGENTIC.md G8) |
| `std/net` time limit (`net::get(url, [], s)`, `net::timeout(s)`) | ✅ | ✅ | v0.0.11 — per request, and the process's own; `0` is none (ZethyCLI G1) |
| Call depth limit `##Depth` | ✅ | ✅ | v0.0.11 — more than 10 000 active calls is a catchable error; a tail call does not count (GLB-133) |
| Memory limit `##Memory`, `--max-memory`, `/etc/zymbol/zymbol.toml` | ✅ | ✅ | v0.0.12 — read live by the allocator (`zymbol_common::memory`, readers in `zymbol-host::memory`); checked at calls and loop turns (D-35) |
| `std/mem` | ✅ | ✅ | v0.0.12 — `available`/`reserve`/`used`/`total`; builtin ids 1000–1003; effect `mem` (D-35) |
| `std/term` (terminal display metrics) | ✅ | ✅ | v0.0.8 — `width`/`pad_*`/`center`/`truncate`; columns via `unicode-width`; builtin ids 600–604 |
| Static undefined-function detection at `check` time | ✅ | — | v0.0.7 — semantic phase (`zymbol-semantic/type_check.rs`) |
| Static argument-count check, all call forms | ✅ | — | v0.0.8 — `f()`, `alias::f()` and `std::f()` alike, fatal before execution; arity table from `zymbol-semantic/call_arity.rs` (REFERENCE.md L28) |
| Auto-free (destruction at last use) | ✅ | ✅ | v0.0.8 — `zymbol-semantic/last_use.rs`; TW frees per statement, VM emits `LoadUnit`; since v0.0.11 the VM also lets go of a call's result when its statement ends (ZYVM-022) |
| `.zyp` packages (`zymbol package`, `zymbol run pkg.zyp`) | ✅ | ✅ | v0.0.8 — CLI/format feature, no grammar surface; VM is the default engine for a `.zyp` |
| `do-while ~>` (post-cond loop) | ❌ | ❌ | **Dismissed 2026-06-12** — infinite loop + `@!` is the idiom; `~>` stays unoccupied |

---

## Appendix A. Normative EBNF Grammar

Source file: [`zymbol-lang.ebnf`](zymbol-lang.ebnf) — version 3.4.0, sprint v0.0.7 with three v0.0.9 correction passes, one for v0.0.10 (2026-10-11: the forms that release added, each probed in all three engines) and one for v0.0.11 (2026-10-21: a unary applies to its operand with its postfix, GLB-145), the v0.0.10 one of which probed every rule it touched against the installed binary.

The canonical grammar is maintained in `zymbol-lang.ebnf`; the copy below is reproduced
**verbatim** from that file (synced 2026-10-25). If they ever diverge, the file wins.

```ebnf
(*
  Zymbol-Lang EBNF Grammar
  Version:    3.4.0
  Generated:  2026-06-12
  Sprint:     v0.0.7, with three v0.0.9 correction passes
              (2026-08-09 targeted; 2026-09-07 collections; 2026-09-07 verified)
              and one for v0.0.10 (2026-10-11, the forms that release added)
              and one for v0.0.11 (2026-10-21, a unary takes its operand's
              postfix: GLB-145)
  Test counts: authoritative via the test suite, not this header.
    Three-engine consensus:  cd ../zyquality && ./zyq suite
    Unit tests:              cargo test

  THE 2026-10-11 PASS (v0.0.10).  Targeted, like the first two: it wrote down
  the forms v0.0.10 added and probed each against the binary in all three
  engines.  It is NOT a second rule-by-rule verification.

  MISSING ALTOGETHER, now written:
    - ##'expr , the Int -> Char cast (GLB-109).  The four mentions of ##' this
      file had were all the typed-input form
    - ##Kind("message") , the error constructor, and the pattern
      ##Kind(name) =>  that reads the message back — the first pattern that
      creates a name
    - the words after the path of a subscript:  </ app.zy -L es --list />
    - a negative number as a literal pattern:  -1 =>  and  -1.5 =>

  ALREADY WRITTEN HERE, AND TRUE OF NO ENGINE UNTIL THIS PASS:
    - loop_pattern listed dictionary_destructure, which is spelled  #( .  The
      Rust parser took the BARE  @ (k: a):ps  in a loop head and not the marked
      one; zyjs took neither.  The bare dictionary pattern is refused since
      GLB-122 on both sides — left of  =  and in a loop head — and the marked
      one is accepted in both, so the rule below finally describes the parser

  NARROWED BY A RULE THAT IS NOT SYNTAX, and noted where a reader would look:
    - the condition of  ?  and  _?  is a Bool and nothing else (GLB-121)
    - a "(" after  $>  or  $|  opens a lambda, as after  $^  (ZYJS-061)
    - an identifier pattern is a read of that name (GLB-124)

  THE IMPLEMENTATION IS NORMATIVE, NOT THIS FILE.  Where they disagreed, the
  parser was right and this grammar was corrected to match it — never the other
  way round.  Every rule changed in the 2026-09-07 verification pass was probed
  against the installed binary, and the probe is named in the comment beside it.

  SCOPE OF THE 2026-09-07 VERIFICATION PASS.

  The earlier passes were *targeted*: they wrote down features known to have
  landed.  This one asked the opposite question of every rule — does the parser
  actually do this? — and found the grammar wrong in both directions.

  ADMITTED WHAT THE PARSER REFUSES (the dangerous direction: a normative grammar
  that blesses programs no engine runs):
    - the indexed assignment  a[i] = v  and all six compound forms  a[i] += v .
      Withdrawn in v0.0.9; compound_assign_op went with it
    - the chained index  m[1][2] , which this file's repeatable postfix_op
      admitted.  Refused since v0.0.9 for reading as well as writing
    - the bare dictionary literal  (a: 1) , refused since v0.0.9 in favour of
      #(a: 1)  (corrected in the collections pass earlier the same day)

  DESCRIBED THE IMPLEMENTATION WRONGLY:
    - "#,|" was documented as an ELEMENT COUNT and "#^|" as a MAXIMUM VALUE.
      They are the two number formats — thousands separators and scientific
      notation.  This had been wrong for as long as the file existed
    - the times loop said "Int expr > 0"; a count of 0 or less runs the body
      zero times and is not an error.  And the condition path no longer reads
      the specifier through truthiness at all
    - id_start / id_continue were given as "letter or symbol"; the real rule is
      stated by exclusion, which is why it takes every script without listing one

  MISSING ALTOGETHER (the parser accepts these; the grammar did not have them):
    - ##_ , the Unit literal          - 0d , the decimal base literal
    - @ (k, v) : pairs , a pattern in the loop head
    - the edit statement  a[2]$~ 99   - a String as a nav step (a dictionary key)

  DANGLING SYMBOLS, now resolved: arg_list (meant call_arg_list), arm_pipe_expr
  (used by match_arm_value and never defined), letter and unicode_symbol_char
  (used by id_start and never declared as terminals).

  A full re-derivation from the parser is `agents/ebnf_regen.md` and still has
  not been run.  What this pass gives is different and weaker: every rule it
  touched is verified, and an untouched corner remains unverified rather than
  normative.

  Source of truth: Rust implementation in interpreter/crates/
    zymbol-lexer   (TokenKind catalog)
    zymbol-parser  (parse rules — 17 source files)
    zymbol-ast     (Statement / Expr enums)

  Supersedes: zymbol-lang.ebnf v2.5.0 (aspirational, several inaccuracies)
  Deprecated: _staging/docs/GRAMMAR_VERIFIED.ebnf v2.1.0

  Changes in 3.1.0 (sprint v0.0.7) — all verified against the parser:
  [C01] input_stmt gains optional typed/validated typespec:
        << ##.(T,D) | ##. | ###(N) | ### | ##"(N) | ##" | ##'  before the prompt (v0.0.7)
  [C02] loop_head: while (@ cond) and times (@ N) loop specs were missing
        from 3.0.0 — added (both predate v0.0.5; grammar omission only)
  [C03] export_item: local rename  name => public_name  added (FatArrow, v0.0.6)
  [C04] collection_update generalized: arr[i]$~, named_tuple["field"]$~ and
        deep  arr[i>j>…]$~  — all forms run in BOTH engines (VM: DeepSet
        instruction). Ranges (..) are not allowed in a $~ path.
  [C05] hot °name corrected: valid as RHS expression too, not only LHS
  [C06] No new syntax for the v0.0.6/v0.0.7 stdlib (std/math, std/random,
        std/json, std/io, std/net, std/db) — consumed via existing
        import_stmt (<# std/name => alias) and module calls (alias::fn)

  Key divergences vs v2.5.0:
  [D01] Module is a closed block: # name { ... }  (not a standalone declaration)
  [D02] >>? is an expression (Expr::TerminalSize), NOT a statement
  [D03] No guard patterns in match (_?, pattern?) — removed from parser
  [D04] ##. / ### / ##!  take a parse_postfix() operand, NOT primary_expr
  [D05] $* (StringRepeat) is new; absent in v2.5.0
  [D06] << #|var|  numeric-cast input is new
  [D07] >>~ has up to 5 sparse slots: (row, col, BKS, fg, bg)  not 4
  [D08] Hot notation °x / x° added (HotIdent / PreHotIdent tokens)
  [D09] Loop labels use @:name  (AtColonLabel), not @@name
  [D10] No \u{hex} escape sequence in strings (removed; not in v2.5.0 either but present in GRAMMAR_VERIFIED.ebnf)
  [D11] Range patterns: only int..int and char..char  (no identifier bounds)
  [D12] Module import uses => alias only  (<= alias is rejected by the parser)
  [D13] >< variable  is CLI args capture  (not § as referred to in docs)
  [D14] Output items use a restricted expression form (arithmetic only, not full expr)
*)

(* ============================================================
   SECTION 1 — PROGRAM STRUCTURE
   ============================================================ *)

(*
  Two distinct file types:
    executable  — starts with optional imports, then statements
    module      — starts with  #  and contains a single module block
*)

program =
    executable_file
  | module_file
  ;

executable_file =
    { import_stmt }
  , { statement }
  ;

(*
  A module file contains exactly ONE module block; nothing is allowed after it.
*)
module_file = module_block ;


(* ============================================================
   SECTION 2 — MODULE SYSTEM
   ============================================================ *)

(*
  Module block encloses everything: imports, optional export list, declarations.
  The module name may be relative (.name) or bare (name).
  The leading dot marks the canonical module path in the file system.
*)
module_block =
    "#" , module_name , "{"
  ,     { import_stmt }
  ,     [ export_block ]
  ,     { module_member }
  , "}"
  ;

module_name = [ "." ] , identifier ;

(*
  Only const declarations, variable declarations, and function declarations
  are allowed at module top-level.  Arbitrary statements are forbidden there
  (E013 diagnostic).
*)
module_member =
    const_decl
  | assignment_stmt
  | function_decl
  ;

(*
  Import statement: <# path => alias
  Only  =>  is accepted as the alias separator.
  The legacy  <=  alias form is rejected by the parser.     [D12]
*)
import_stmt = "<#" , module_path , "=>" , identifier ;

module_path =
    ( "./" | "../" | "/" | "~/" ) , { path_segment , "/" } , path_segment
  | path_segment , { "/" , path_segment }
  ;

path_segment = identifier ;

(*
  Export block: declares which functions are publicly visible.
  Placed inside the module block, before any member declarations.

  OPTIONAL IN THE GRAMMAR, REQUIRED BY SEMANTIC ANALYSIS.  This production is
  reached through  [ export_block ]  in module_block, so a module without one
  parses — and is then refused as E014, "module does not declare what it
  exports".  The rule lives in semantic analysis rather than here so that
  `zymbol check` reports it and all three engines inherit one implementation
  (REFERENCE.md L48, decided 2026-09-04).  It used to be undefined, and the
  three engines filled the silence three ways: the tree-walker exported
  everything, the register VM and the JavaScript engine exported nothing, and
  `zymbol check` reported neither.
  Gate: zyquality/reject/modules/04_module_without_export_block_m.zy

  THE ITEM LIST MAY BE EMPTY.  "#> { }" is how a module says it exports
  nothing — a namespace, or one whose surface is not decided yet — and without
  it the rule above would forbid a legitimate module.
  Gate: zyquality/corpus/modules_scope/exporta_nada.zy

  The block belongs INSIDE the module block.  A "#>" at file top level, with no
  enclosing module_block, is not in this grammar, and all three engines refuse
  it: "an export block belongs inside a module block".
  Gate: zyquality/reject/modules/export_block_at_file_level_m.zy
*)
export_block = "#>" , "{" , [ export_item , { "," , export_item } ] , "}" ;

(*
  An export item is a bare name (export a local declaration) or a re-export that
  pulls a function or constant from an imported module, optionally renamed with =>.
*)
export_item =
    identifier , [ "=>" , identifier ]           (* export local declaration, optional rename (v0.0.6) *)
  | identifier , "::" , identifier , [ "=>" , identifier ]   (* re-export module fn *)
  | identifier , "." , identifier , [ "=>" , identifier ]    (* re-export module const *)
  ;


(* ============================================================
   SECTION 3 — STATEMENTS
   ============================================================ *)

(*
  Complete statement dispatch as implemented in parse_statement().
  Whitespace (including newlines) between statements is silently consumed.
  ¶  and  \\  are the ONLY tokens that produce explicit newline statements.
*)
statement =
    output_stmt              (* >> *)
  | tui_block_stmt           (* >>| { } *)
  | output_pos_stmt          (* >>~ (...) > items, or >>~ (row, col): the cursor *)
  | clear_screen_stmt        (* >>! *)
  | input_stmt               (* << var  or  << #|var| *)
  | key_input_stmt           (* <<| var  or  <<|? var, + optional ", mods" *)
  | cli_args_capture         (* >< var *)
  | if_stmt                  (* ? cond { } *)
  | match_stmt               (* ?? expr { } *)
  | loop_stmt                (* @ { }  or  @ item : iterable { } *)
  | break_stmt               (* @!  or  @:label! *)
  | continue_stmt            (* @>  or  @:label> *)
  | sleep_stmt               (* @~ duration *)
  | try_stmt                 (* !? { } :! { } :> { } *)
  | newline_stmt             (* ¶  or  \\ *)
  | lifetime_end             (* \variable *)
  | return_stmt              (* <~ [expr] *)
  | function_decl            (* name(params) { } *)
  | const_decl               (* name := expr *)
  | assignment_stmt          (* name = expr  and compound forms *)
  | destructure_assign       (* [a,b]=expr, (a,b)=expr  or  #(k: v)=expr *)
  | collection_update_stmt   (* a[2]$~ 99 — the edit statement (v0.0.9) *)
  | set_numeral_mode         (* #09#  (numeral-system switch) *)
  | bash_exec_stmt           (* <\ args \> *)
  | expr_stmt                (* function call as void statement *)
  ;

(*
  A block is a brace-delimited sequence of statements.
*)
block = "{" , { statement } , "}" ;


(* ============================================================
   SECTION 4 — OUTPUT STATEMENTS
   ============================================================ *)

(*
  Basic output: zero or more items space-separated on the same logical line.
  Items are terminated by ¶, \\, }, EOF, or any statement-starting token.
  Items use a restricted expression form: arithmetic (+,-,*,/,%,^) and all
  postfix operators, but NOT comparison or logical operators at top level.
  Use parentheses for full expressions: >> (a == b) ¶
*)
output_stmt = ">>" , { output_item } ;

output_item =
    output_item_add
  | interpolated_string      (* expanded inline: no extra parens needed *)
  ;

output_item_add =
    output_item_mul
  | output_item_add , "+" , output_item_mul
  | output_item_add , "-" , output_item_mul
  ;

output_item_mul =
    output_item_term
  | output_item_mul , "*" , output_item_term
  | output_item_mul , "/" , output_item_term
  | output_item_mul , "/!" , output_item_term      (* v0.0.13: integer division *)
  | output_item_mul , "%" , output_item_term
  ;

(*  A unary is a term: `*`, `/`, `%` and `^` still apply after it, and its
    operand takes the postfix first, as everywhere (GLB-145): >> -v[1] ¶  *)
output_item_term =
    output_item_unary , [ "^" , output_item_term ]
  ;

output_item_unary =
    primary_expr , [ output_item_postfix ]
  | ( "!" | "-" | "+" ) , output_item_unary
  ;

(*
  output_item_postfix mirrors the regular postfix chain but does NOT
  form a function call if the base is a literal  (bug fix BUG-06).
*)
output_item_postfix =
    "[" , expr , "]"                       (* indexing *)
  | nav_index                               (* deep / flat / structured extract *)
  | "." , identifier                        (* member access *)
  | "(" , call_arg_list , ")"              (* call — only if base is not a literal *)
  | collection_postfix
  | string_postfix
  | data_postfix
  | error_postfix
  ;

(*
  TUI block: wraps arbitrary statements in a TUI rendering context.
*)
tui_block_stmt = ">>|" , block ;

(*
  Positioned output: moves the cursor before printing.
  The position is a sparse tuple of up to 5 optional slots.
  Absent slots are indicated by bare commas.  Items follow  > .
  Alternative form: >>~ variable > items  (variable must eval to a dense tuple).
  With no  >  it is the cursor (D-16, v0.0.12): nothing is printed and the
  terminal's cursor is shown at (row, col), or hidden by (0, 0). Exactly two
  slots, both written; a variable must eval to a tuple of two Ints.
*)
output_pos_stmt =
    ">>~" , ( sparse_pos_tuple | place ) , ">" , { output_item }
  | ">>~" , ( "(" , expression , "," , expression , ")" | place )
  ;

place = identifier , { postfix_op } ;    (* at, d.at, ps[1] *)

sparse_pos_tuple =
    "(" , pos_slot , "," , pos_slot , [ "," , pos_slot , [ "," , pos_slot , [ "," , pos_slot ] ] ] , ")"
  ;

pos_slot = [ expr ] ;    (* absent slot is just empty — the comma acts as placeholder *)

(*
  Clear screen.
*)
clear_screen_stmt = ">>!" ;

(*
  Terminal size expression (NOT a statement).    [D02]
  Evaluated inline wherever a primary expression is expected.
*)
terminal_size_expr = ">>?" ;


(* ============================================================
   SECTION 5 — INPUT STATEMENTS
   ============================================================ *)

(*
  Standard string input (stores raw string in variable).
  Numeric cast input  << #|var|  reads and immediately converts to int/float.  [D06]
  Typed/validated input (v0.0.7): an input_typespec BEFORE the prompt constrains
  and converts the value at read time; invalid input re-prompts until valid,
  end-of-input aborts.  [C01]
  Optional prompt string is printed before waiting for input.
*)
input_stmt =
    "<<" , [ input_typespec ] , [ prompt_string ] , identifier
  | "<<" , [ prompt_string ] , "#|" , identifier , "|"     (* legacy numeric cast *)
  ;

input_typespec =
    "##." , [ "(" , uint , "," , uint , ")" ]   (* Float; (T,D) = max total digits, max decimals *)
  | "###" , [ "(" , uint , ")" ]                (* Int; (N) = max digit count *)
  | '##"' , [ "(" , uint , ")" ]                (* String; (N) = max character count *)
  | "##'"                                       (* exactly one character -> Char *)
  ;

uint = digit , { digit } ;

prompt_string = string_literal | interpolated_string ;

(*
  Key input: captures a single keypress.
  <<|   blocking  — waits until a key is pressed.
  <<|?  non-blocking — returns immediately with '\0' if no key is queued.
  The optional second identifier receives the modifiers held, as an Int:
  Shift = 1, Alt = 2, Ctrl = 4 (D-14). It must differ from the first.
*)
key_input_stmt =
    ( "<<|" | "<<|?" ) , identifier , [ "," , identifier ]
  ;

(*
  CLI arguments capture: binds the command-line argument array to a variable.
*)
cli_args_capture = "><" , identifier ;

(*
  Newline statement: emits a line break.  Acts as statement terminator in
  output items and return values.
*)
newline_stmt = "¶" | "\\\\" ;

(*
  Numeral mode switch: changes the active digit block (Unicode numeral system).
  #09# resets to ASCII.  The two characters must be the 0 and 9 digits of the
  SAME Unicode digit block (e.g.  #०९#  for Devanagari, #০৯# for Bengali).
*)
set_numeral_mode = "#" , zero_digit , nine_digit , "#" ;
zero_digit = (* Unicode code-point whose digit_value in some block is 0 *) ;
nine_digit  = (* Unicode code-point whose digit_value in the same block is 9 *) ;


(* ============================================================
   SECTION 6 — CONTROL FLOW
   ============================================================ *)

(*
  IF statement.
  Condition is a full expression.  else-if chain uses _?; else branch uses _.
*)
(*
  The condition is a Bool and nothing else: there is no truthiness (GLB-121,
  v0.0.10).  The grammar cannot say so — any expr parses here — so it is said
  where a reader looks: a condition whose type the analyser knows and is not
  Bool is refused before the program runs ("a condition must be a Bool, got
  [Int]"), and one that arrives through a parameter is a ##Type error at run
  time, before either block runs.  The same holds for each  _? .
*)
if_stmt =
    "?" , expr , block
  , { "_?" , expr , block }
  , [ "_" , block ]
  ;

(*
  MATCH statement or expression.
  ?? is the match operator.  Cases are newline-separated (no commas).
  Each arm: pattern => value  or  pattern => { block }.
  An arm may have BOTH a value and a trailing block.
*)
match_stmt =
    "??" , expr , "{"
  , { match_arm }
  , "}"
  ;

match_expr = match_stmt ;    (* same syntax; context decides statement vs expression *)

match_arm =
    pattern , "=>" , ( match_arm_block | match_arm_value , [ block ] )
  ;

match_arm_block = block ;

(*
  match_arm_value uses a restricted expression form: logical ops (||, &&) and
  arithmetic are valid, but bare comparison operators (<, >, <=, >=, ==, <>)
  are NOT allowed at top level to avoid ambiguity with the next arm's
  comparison pattern.  Comparisons inside parentheses are fine.
*)
match_arm_value = arm_pipe_expr ;

(*
  arm_pipe_expr is  pipe_expr  with the bare comparison operators removed at top
  level, so an arm's value cannot be mistaken for the next arm's comparison
  pattern.  Parenthesised comparisons are unaffected: `_ => (a == b)` is fine.
*)
arm_pipe_expr =
    arm_logic_or_expr
  | arm_pipe_expr , "|>" , postfix_expr , [ "(" , pipe_arg_list , ")" ]
  ;

arm_logic_or_expr =
    arm_logic_and_expr
  | arm_logic_or_expr , "||" , arm_logic_and_expr
  ;

arm_logic_and_expr =
    addition_expr
  | arm_logic_and_expr , "&&" , addition_expr
  ;

(*
  TRY / CATCH / FINALLY.
  At least !? { } is required.  Multiple typed catch clauses are allowed.
  ##_ is a wildcard error type (catches any error).
*)
try_stmt =
    "!?" , block
  , { ":!" , [ "##" , ( identifier | "_" ) ] , block }
  , [ ":>" , block ]
  ;


(* ============================================================
   SECTION 7 — LOOPS
   ============================================================ *)

(*
  Infinite loop: @ { body }
  While loop:   @ cond { body }       (Bool expr, re-evaluated each iteration)
  Times loop:   @ n { body }          (Int expr, evaluated ONCE -> n executions)
  For-each: @ item : iterable { body }
  For-range: @ i : start..end { body }  or  @ i : start..end:step { body }
  With a pattern: @ (k, v) : pairs { body }   (v0.0.9)
  Labeled: @:label { body }   (the label token is @:identifier)

  The colon is what makes a label. @n { body } is @ n { body }: n executions.
  The fused label (@label) was replaced by @:label in v0.0.4.
*)
loop_stmt =
    loop_head , block
  ;

loop_head =
    ( "@" | loop_label ) , [ loop_spec ]
  ;

loop_label = "@:" , identifier ;    (* lexed as a single AtColonLabel token *)

loop_spec =
    loop_binding         (* for-each / for-range:  item : iterable *)
  | expr                 (* AN INT IS A COUNT, ANYTHING ELSE A CONDITION  [C02] *)
  ;

(*
  A SPECIFIER IS A COUNT OR A CONDITION — there is no truthiness (v0.0.9).

    @ 5     Int  -> a count, evaluated ONCE.  n <= 0 runs the body zero times;
                   it is not an error and it is not "positive Int" as this
                   grammar said until v0.0.9.
    @ cond  Bool -> a condition, re-evaluated each iteration.
    anything else (array, float, string, Unit) -> a RUN-TIME ERROR,
                   "loop expects a count or a condition, got <type>",
                   and a static warning where the analyser can tell.

  Truthiness used to be applied here and no two engines agreed on what it meant:
  `@ []` ran zero times in the tree-walker, forever in the register VM, and
  raised in the fourth engine.  Refusing the form is the only answer that is the
  same everywhere.  To walk a collection use  @ x:items ; to count its elements,
  @ items$# .
  Gates: zyquality/corpus/loops/13_specifier_forms.zy (the forms that run)
         zyquality/reject/loops/                      (the ones that must not)
*)

(*
  The binding is a NAME or a PATTERN (v0.0.9): the same pattern language the
  destructuring assignment uses, in the loop head.  On a dictionary,
  `@ (k, v):d` hands over (key, value) pairs while `@ k:d` yields keys.
*)
loop_binding = ( identifier | loop_pattern ) , ":" , expr ;

loop_pattern =
    array_destructure_pattern
  | positional_tuple_destructure
  | dictionary_destructure
  ;

(*
  Break: exits the nearest loop or the named ancestor.
  @!         — exits the nearest enclosing loop (no label).
  @:label!   — exits the loop whose header was  @:label  (fused token).
  The legacy space-separated form  @! label  was removed in v0.0.5.
*)
break_stmt =
    "@!"
  | "@:" , identifier , "!"    (* fused AtColonLabelBreak token *)
  ;

(*
  Continue: skips to the next iteration.
  @>         — continues the nearest enclosing loop.
  @:label>   — continues the loop named  label  (fused token).
  The legacy space-separated form  @> label  was removed in v0.0.5.
*)
continue_stmt =
    "@>"
  | "@:" , identifier , ">"   (* fused AtColonLabelContinue token *)
  ;

(*
  Sleep: pauses execution for the given duration.
  Duration is a full expression (evaluated to milliseconds or seconds).
*)
sleep_stmt = "@~" , expr ;


(* ============================================================
   SECTION 8 — FUNCTIONS AND LAMBDAS
   ============================================================ *)

(*
  Function declaration: name(params) { body }
  Detected by: Ident  LParen  ...  RParen  LBrace
  (parser uses 1-token look-ahead and a bracket scan to distinguish from
   function-call statements)
*)
function_decl = identifier , "(" , [ param_list ] , ")" , block ;

param_list = parameter , { "," , parameter } ;

parameter = identifier , [ param_modifier ] ;

(*
  Parameter modifiers:
    name~   — mutable: caller's copy may be modified inside the function
    name<~  — output: written back to the caller's variable on return
  Plain  name  means normal (immutable pass-by-value).
*)
param_modifier = "~" | "<~" ;

(*
  Return statement: <~ [expr]
  The return value supports juxtaposition concatenation on the same line.
  An empty <~ (followed by delimiter) returns Unit.
*)
return_stmt = "<~" , [ juxtapose_chain ] ;

(*
  Lambda expression forms:
    x -> expr                    single parameter, expression body
    (x -> expr)                  single parameter in parens (closures)
    (a, b, c) -> expr            multi-parameter, expression body
    x -> { block }               single parameter, block body
    (a, b) -> { block }          multi-parameter, block body
    () -> expr                   zero parameters — a thunk (v0.0.9)
    () -> { block }              zero parameters, block body

  The empty parameter list is unambiguous: "()" is not an empty tuple (there is
  no such value) and a call's parentheses always follow a callable, so "(" ")"
  "->" can only begin a lambda.

  When passed to HOF operators ($>, $|, $<, $^), a bare identifier is also
  accepted as a function reference (not a lambda but resolves to Expr::Identifier).
*)
lambda_expr =
    lambda_params , "->" , lambda_body
  ;

lambda_params =
    identifier                                          (* single param *)
  | "(" , [ identifier , { "," , identifier } ] , ")"   (* zero, one or many *)
  ;

(*
  A block body that ends without  <~  gives  ##_ , as a named function's does
  (ZYTW-015, v0.0.10):  lam = () -> { >> "x" ¶ }  is a callback called for its
  effect.  The tree-walker alone refused it until then.

  After  $>  and  $|  — as after  $^  — a "(" opens a lambda, so a named function
  goes WITHOUT parentheses:  nums$> double .   nums$> (double)  is "expected
  '->' in lambda expression" in every engine (ZYJS-061).
*)
lambda_body = expr | block ;

(*
  Function call expression: callable(args...)
  callable may be any expression that evaluates to a function.
*)
function_call_expr = expr , "(" , [ call_arg_list ] , ")" ;

(*
  An argument is a juxtapose_chain, not a bare expr: `f("hello " name)` passes one
  concatenated string (v0.0.8, REFERENCE.md L25).  A comma still separates arguments,
  and a following "(" never continues the chain here — it is ambiguous with a lambda,
  a tuple and a grouped expression.
*)
call_arg_list = juxtapose_chain , { "," , juxtapose_chain } ;


(* ============================================================
   SECTION 9 — VARIABLES
   ============================================================ *)

(*
  Assignment statement: name = expr  (and compound / indexed forms).
  Hot identifiers (°name  and  name°) are valid LHS for assignments.
  The RHS uses juxtaposition concatenation: s = "hello" ' ' name " world"
*)
assignment_stmt =
    lhs , "=" , juxtapose_chain        (* regular *)
  | lhs , "+=" , expr
  | lhs , "-=" , expr
  | lhs , "*=" , expr
  | lhs , "/=" , expr
  | lhs , "/!=" , expr
  | lhs , "%=" , expr
  | lhs , "^=" , expr
  | identifier , "++"                  (* expands to  name = name + 1 *)
  | identifier , "--"                  (* expands to  name = name - 1 *)
  ;

lhs = identifier | hot_identifier ;

(*
  THE INDEXED ASSIGNMENT IS WITHDRAWN (v0.0.9).  This grammar carried

      identifier , "[" , expr , "]" , compound_assign_op , expr

  with compound_assign_op = "=" | "+=" | "-=" | "*=" | "/=" | "/!=" | "%=" | "^=" .
  The parser refuses ALL SEVEN (zymbol-parser/src/variables.rs:49,87):

      a[1] = 9    a[1] += 9    a[1] ^= 9
      → error: indexed assignment does not exist: 'a[…] =' is not a form of Zymbol

  "=" means "this NAME now holds this value", and  a[1] = 9  names nothing: it
  reaches inside a structure and changes a part.  Modifying is  $~ , which says
  so, and it is one rule for the array, the dictionary and (as a refusal) the
  positional tuple.  See collection_update_stmt below and COLLECTIONS.md.
  Gate: zyquality/reject/collections/ (05_indexed_assign_dict.zy and siblings)

  compound_assign_op is gone with it: no production uses it any more.
*)

(*
  Edit statement (v0.0.9): a collection_update used for its effect.  This is what
  replaced the indexed assignment, and it had to land FIRST — refusing the old
  form while the new one did not parse would have left the language with no way
  to change an element at all.

  The rule of the result: the same operator answers differently depending on what
  the surrounding code does with it.  Discarded (a statement) it MODIFIES in
  place; used (an expression) it BUILDS and leaves the original alone.

      a[2]$~ 99            — statement: modifies a
      b = a[2]$~ 99        — expression: builds b, a untouched
*)
collection_update_stmt = collection_update ;

(*
  Constant declaration: name := expr
  Immutable after binding.  Supports juxtaposition RHS.
*)
const_decl = identifier , ":=" , juxtapose_chain ;

(*
  Destructure assignment.
  Array form: [a, b, *rest, _] = expr
  Positional tuple form: (a, b, *rest) = expr
  Dictionary form: #(field1: var1, field2: var2) = expr

  The bracket shape is TYPED and checked at run time (REFERENCE.md L32): an
  array pattern requires an array, a tuple pattern a tuple.  The last name
  ABSORBS the remainder (L33), taking the container's shape, or  ##_  when
  nothing is left — destructuring never fails on length.
  Only one  *rest  per pattern; two are ambiguous by definition.
*)
destructure_assign =
    array_destructure_pattern , "=" , expr
  | positional_tuple_destructure , "=" , expr
  | dictionary_destructure , "=" , expr
  ;

array_destructure_pattern =
    "[" , destructure_item , { "," , destructure_item } , "]"
  ;

positional_tuple_destructure =
    "(" , positional_destructure_item , { "," , positional_destructure_item } , ")"
  ;

(*
  The mark is part of the pattern as it is of the literal (GLB-122, v0.0.10).
  The bare  (name: n) = d  ran in every engine until 2026-10-11, a release after
  the bare literal  (a: 1)  was refused; it is "a dictionary pattern is written
  `#(…)`" now, left of  =  and in a loop head alike.
*)
dictionary_destructure =
    "#(" , identifier , ":" , identifier , { "," , identifier , ":" , identifier } , ")"
  ;

destructure_item =
    identifier                (* bind to name *)
  | "_"                       (* ignore *)
  | "*" , identifier          (* rest / spread *)
  ;

positional_destructure_item =
    identifier
  | "*" , identifier
  ;

(*
  Lifetime end: explicitly destroys a variable and frees its resources.
*)
lifetime_end = "\\" , identifier ;

(*
  Juxtaposition concatenation: same-line adjacent primary values are implicitly
  concatenated (BinaryOp::Concat).  Works for strings, chars, numbers, identifiers.
  Used by assignments, const declarations, and return statements.
*)
juxtapose_chain = expr , { juxtapose_token } ;

(*
  Tokens that may start a juxtaposed continuation (same source line only):
  string_literal, interpolated_string, char_literal, integer, float,
  bool_literal, identifier, hot_identifier.
*)
juxtapose_token =
    string_literal
  | interpolated_string
  | char_literal
  | integer_literal
  | float_literal
  | bool_literal
  | identifier
  | hot_identifier
  ;


(* ============================================================
   SECTION 10 — EXPRESSIONS
   ============================================================ *)

(*
  Full expression hierarchy, lowest to highest precedence:
    1.  Pipe           |>
    2.  Logical OR     ||
    3.  Logical AND    &&
    4.  Comparison     ==  <>  <  >  <=  >=
    5.  Range          ..  (and ..  :step; each part an addition —
                                    BUG-ZYE-009, 2026-12-07)
    6.  Addition       +  -
    7.  Multiplication *  /  /!  %
    8.  Power          ^   (right-associative)
    9.  Unary          !  -  +   (applies to the operand WITH its postfix:
                                    -v[1] is -(v[1]) — GLB-145, 2026-10-21)
    10. Postfix        []  .  ()  $ops  #ops  ::
    11. Primary        literals  identifiers  (...)  [...]  calls  lambdas  ...
*)
expr = pipe_expr ;

(*  Pipe operator: value |> func(_)  or  value |> func  (implicit placeholder)  *)
pipe_expr =
    logic_or_expr
  | pipe_expr , "|>" , postfix_expr , [ "(" , pipe_arg_list , ")" ]
  ;

pipe_arg_list = pipe_arg , { "," , pipe_arg } ;
pipe_arg = expr | "_" ;    (* _ is a positional placeholder for the piped value *)

logic_or_expr =
    logic_and_expr
  | logic_or_expr , "||" , logic_and_expr
  ;

logic_and_expr =
    comparison_expr
  | logic_and_expr , "&&" , comparison_expr
  ;

comparison_expr =
    range_expr
  | comparison_expr , ( "==" | "<>" | "<" | ">" | "<=" | ">=" ) , range_expr
  ;

(*
  Range expression: start..end  or  start..end:step
  `..` binds looser than arithmetic and tighter than comparison: each of the
  three parts is an addition, so  @ i:r1 + 1..r2 - 1  runs from r1 + 1 to
  r2 - 1 (BUG-ZYE-009, decided by the author on 2026-12-07). Until then the
  parts were postfix expressions, and the two Rust parsers read that loop as
  r1 + (1..r2) - 1 and refused it; the browser engine read it as written.
  A range is still only an iterable (D4): anywhere but the head of a for-each
  loop it is refused, "ranges can only be used in for-each loops".
*)
range_expr =
    addition_expr
  | addition_expr , ".." , addition_expr , [ ":" , addition_expr ]
  ;


addition_expr =
    mul_expr
  | addition_expr , "+" , mul_expr
  | addition_expr , "-" , mul_expr
  ;

mul_expr =
    power_expr
  | mul_expr , "*" , power_expr
  | mul_expr , "/" , power_expr        (* always a Float, v0.0.13 *)
  | mul_expr , "/!" , power_expr       (* two Ints, an Int cut toward zero, v0.0.13 *)
  | mul_expr , "%" , power_expr
  ;

(*  Power is right-associative: 2^3^4 = 2^(3^4)  *)
power_expr =
    postfix_expr
  | postfix_expr , "^" , power_expr
  ;

(*
  A unary applies to its operand together with the operand's postfix chain
  (GLB-145, decided 2026-10-21): -v[1] is -(v[1]), !seen$? x is !(seen$? x),
  -d.k is -(d.k). Until then the Rust parsers read (-v)[1] — negating an array,
  which can only fail — except for calls. `^` is not a postfix: -2 ^ 2 is
  (-2) ^ 2 = 4. `postfix_expr` keeps its name because every production below
  names it; it is the level that includes the unary.
*)
postfix_expr = unary_expr ;

unary_expr =
    operand_expr
  | "!" , unary_expr
  | "-" , unary_expr
  | "+" , unary_expr
  ;

(*
  Postfix chain (applied left-to-right on a primary).
*)
operand_expr = primary_expr , { postfix_op } ;

(*
  ONE BRACKET GROUP PER ACCESS.  This production is repeatable, so the grammar
  alone would admit  m[1][2] .  The parser REFUSES it (v0.0.9):
    error: chained index does not exist: 'm[…][…]' is not a form of Zymbol
    help:  nesting is navigated with '>', so this is 'm[i>j]'

  The rule governs how an element is ADDRESSED, not what is done with it, so the
  chain is refused as soon as it is read — read, bind, edit, build, any other $.
  What stays legal is a bracket after something that is not itself an access:
  `[1,2,3][2]`, `f()[2]`, and indexing what an extraction BUILT — an extraction
  does not descend into m, it collects paths into a new collection.
  Gates: zyquality/reject/collections/11_corchetes_encadenados.zy
         zyquality/addressing/  (24 cells: every chained receiver refused,
                                 every navigator receiver accepted)
*)
postfix_op =
    "[" , expr , "]"                (* regular indexing — not chainable *)
  | nav_index                        (* deep / flat / structured navigation *)
  | "." , identifier                 (* member access  obj.field *)
  | "::" , identifier , [ "(" , call_arg_list , ")" ]  (* module call  alias::fn(args) *)
  | "(" , [ call_arg_list ] , ")"   (* function call *)
  | collection_postfix
  | string_postfix
  | data_postfix
  | error_postfix
  ;


(* ============================================================
   SECTION 11 — COLLECTION OPERATORS ($ postfix)
   ============================================================ *)

(*
  All collection and string $ operators are postfix, left-binding.
  They are available in both regular expressions and output items.
*)
collection_postfix =
    "$#"                                    (* length:  arr$# *)
  | "$+" , expr                            (* append:  arr$+ val *)
  | "$+[" , expr , "]" , expr              (* insert at index:  arr$+[i] val *)
  | "$-" , expr                            (* remove first occurrence:  arr$- val *)
  | collection_remove_positional           (* remove at position/range:  arr$-[...] *)
  | "$--" , expr                           (* remove all occurrences:  arr$-- val *)
  | "$?" , expr                            (* contains:  arr$? val *)
  | collection_update                      (* update element:  arr[i]$~ val *)
  | collection_slice                       (* slice:  arr$[...] *)
  | "$>" , hof_callable                    (* map:  arr$> (x -> x*2) *)
  | "$|" , hof_callable                    (* filter:  arr$| (x -> x>0) *)
  | "$<" , hof_callable                    (* reduce:  arr$< (acc x -> acc+x) *)
  | "$^+"                                  (* sort ascending  *)
  | "$^-"                                  (* sort descending *)
  | "$^" , hof_callable                   (* sort custom:  arr$^ (a b -> a > b) *)
  ;

(*
  The value of  $+ ,  $+[i] ,  $- ,  $-- ,  $? ,  $?? ,  $/  and  $*  is a primary with
  its  [ ] ,  .  and  ( ) : it ends at the next  $ .  So  a$- 1$- 2  is  (a$- 1)$- 2 ,
  s$/ ","$#  counts the pieces, and a value that needs a  $  of its own is written in
  parentheses:  a$- (b$#) .
*)

(*
  HOF callable: lambda expression  OR  bare identifier (function reference).
*)
hof_callable = lambda_expr | identifier ;

(*
  collection_remove_positional — arr$-[index]  or  arr$-[start..end]  or  arr$-[start:count]
  All four boundary variants are supported; start/end may be negative.
*)
collection_remove_positional =
    "$-[" , addition_expr , "]"               (* single index:    arr$-[i] *)
  | "$-[" , addition_expr , ".." , addition_expr , "]" (* explicit range:  arr$-[start..end] *)
  | "$-[" , ".." , addition_expr , "]"        (* open start:      arr$-[..end] *)
  | "$-[" , addition_expr , ".." , "]"        (* open end:        arr$-[start..] *)
  | "$-[" , ".." , "]"                        (* remove all:      arr$-[..] *)
  | "$-[" , addition_expr , ":" , addition_expr , "]" (* count-based:     arr$-[start:count] *)
  ;

(*
  collection_update — requires an already-indexed LHS; returns a NEW collection.  [C04]
  The  $~  token is only valid when the left-hand expression is an index expr:
    arr[i]$~ val           — array element (1-based, negative allowed)
    tuple[i]$~ val         — positional tuple by index (builds; a tuple never changes)
    d["field"]$~ val       — dictionary by key (v0.0.6); adds the key if absent (v0.0.9).
                             A dictionary is NOT addressed by position: d[1] is an error
    arr[i>j>…]$~ val       — deep update through a nav path (scalar steps only;
                             ranges (..) are not allowed in a $~ path)
*)
collection_update = ( index_expr | nav_index_expr ) , "$~" , expr ;
index_expr     = postfix_expr , "[" , expr , "]" ;
nav_index_expr = postfix_expr , nav_index ;

(*
  collection_slice — arr$[start..end]  or  arr$[start:count]
  start/end may be negative (counts from end).
*)
collection_slice =
    "$[" , addition_expr , ".." , addition_expr , "]" (* explicit range:  arr$[start..end] *)
  | "$[" , ".." , addition_expr , "]"         (* open start:      arr$[..end] *)
  | "$[" , addition_expr , ".." , "]"         (* open end:        arr$[start..] *)
  | "$[" , addition_expr , ":" , addition_expr , "]" (* count-based:     arr$[start:count] *)
  ;


(* ============================================================
   SECTION 12 — STRING OPERATORS ($ postfix on strings)
   ============================================================ *)

string_postfix =
    "$??" , postfix_expr                        (* find all positions:  str$?? sub *)
  | "$++" , postfix_expr , ":" , postfix_expr   (* insert at position:  str$++ pos : sub *)
  | string_replace                              (* replace:  str$~~[from:to]  or  str$~~[from:to:n] *)
  | "$/" , postfix_expr                         (* split:  str$/ delim *)
  | "$*" , postfix_expr                         (* repeat:  str$* n  [D05] *)
  | string_concat_build                         (* $++ same-line juxtaposition form *)
  ;

(*
  string_replace — str$~~[pattern:replacement]  or  str$~~[pattern:replacement:count]
  count limits how many occurrences are replaced (omit to replace all).
*)
string_replace =
    "$~~[" , expr , ":" , expr , "]"            (* replace all:     str$~~[pat:rep] *)
  | "$~~[" , expr , ":" , expr , ":" , expr , "]"  (* replace first N: str$~~[pat:rep:n] *)
  ;

(*
  $++ concat-build: builds a new string by appending same-line juxtaposed items.
  No  pos : sub  argument in this form; items follow directly.
*)
string_concat_build = "$++" , postfix_expr , { postfix_expr } ;


(* ============================================================
   SECTION 13 — DATA / TYPE OPERATORS
   ============================================================ *)

(*
  Numeric cast operators (prefix, before the operand).
  The operand is parsed at postfix level  (#.  ###  ##!).         [D04]
*)
data_prefix =
    "##." , postfix_expr                   (* cast to Float *)
  | "###" , postfix_expr                   (* cast to Int  (round) *)
  | "##!" , postfix_expr                   (* cast to Int  (truncate) *)
  ;

(*
  ##'expr  (GLB-109, v0.0.10) turned an Int code point into its Char.  REMOVED
  in v0.0.12 (D-24), with  ##!  on a Char: a code becomes its character with
  |n|  and a character its code with  #|c|  (D-25, base_conversion below).
  Both are refused before the program
  runs, with a help line that names it.  The mark after  <<  is still the
  typed-input form — one character read from the keyboard.
  Probe:  >> ##'65 ¶   → error: the cast '##'' does not exist  (four engines, 2026-11-24)
*)

(*
  The error constructor (GAP-GOL-003, v0.0.10):  ##Kind("message")  builds a
  soft error VALUE — the spelling an error prints as, and the kind a  :!
  matches.  The kind is any name in any script; the message is a String.
   v$!  sees it,  v$!!  propagates it, and no  :!  catches it, because nothing
  was raised.  Fused: "##Kind (" with a space is not this form.
  Probe:  e = ##Κανόνας("regla")   >> e ¶   → ##Κανόνας(regla)
*)
error_construct = "##" , identifier , "(" , juxtapose_chain , ")" ;

(*
  Pipe-style operators that wrap an expression in |…|.
  The inner expression is parsed at full  expr  level.
*)
data_postfix =
    "#?"                                   (* type metadata:  expr#? *)
  ;

(*
  VERIFIED 2026-09-07 against the binary.  Two of these were described wrongly
  for as long as this file has existed: "#,|" is NOT an element count and "#^|"
  is NOT a maximum value.  They are the two number FORMATS.

    #|expr|          numeric eval / cast — parses text to Int/Float.  Reads a
                     digit in ANY of the 69 supported scripts, and a text with a
                     base prefix: #|"0x41"| is 65.  A Char is its code (D-25,
                     v0.0.12): #|'A'| is 65 and #|'7'| is 55 — the digit's value
                     is the text's, #|"{c}"| (from v0.0.9 to D-25 #|'७'| was 7).
                     Fail-safe: returns its input unchanged when it cannot
                     convert.
    #,|12345.678|    → 12,345.678     thousands separators
    #^|12345.678|    → 1.2345678e4    scientific notation
    #.2|x|           → round to 2 decimals
    #!2|x|           → truncate to 2 decimals

  #, and #^ write their digits in the ACTIVE numeral script (v0.0.9), and the
  separators follow the script; the pair never inverts — "," groups and "."
  divides, in every script.
*)
data_wrapped_expr =
    "#|" , expr , "|"                     (* numeric eval / cast:  #|expr| *)
  | "#,|" , expr , "|"                   (* thousands separators *)
  | "#^|" , expr , "|"                   (* scientific notation *)
  | "#." , integer_literal , "|" , expr , "|"  (* round to N decimals: #.N|expr| *)
  | "#!" , integer_literal , "|" , expr , "|"  (* truncate to N decimals: #!N|expr| *)
  | base_conversion
  ;

(*
  Base conversion — no rule in this file until 2026-11-24, though every engine
  has parsed it since v0.0.4.  Three doors, one per result (D-25, decided by
  the author 2026-11-24): a base gives the TEXT in that base, the bare bars
  give the CHARACTER, and  #|…|  (above) gives the NUMBER.

    operand            0x|…|    0d|…|    0o|…|    0b|…|          |…|
    Char 'A'           "0x41"   "0d65"   "0o101"  "0b01000001"    'A'
    Int 65             "0x41"   "0d65"   "0o101"  "0b01000001"    'A'
    Text "0b01000001"  "0x41"   "0d65"   "0o101"  "0b01000001"    'A'
    Text "41"          "0x41"   "0d41"   "0o041"  ##Parse         ')'

  A text may carry a sign and any of the four prefixes; without one it is read
  in the base of the door, or in decimal for the bare bars.  The texts never
  have fewer digits than a byte takes in that base (D-23): 0x00, 0o000,
  0b00000000; the decimal is unpadded, and a negative one has its sign in front.
  A code with no character is ##Range; a text past the integer range is
  ##Range; digits not of the base are ##Parse; a Float or a Bool is ##Type.
  Two bars together lex as  ||  — write  |(#|c| + 1)|.  Outside every other
  pair of bars,  |…|  opens an operand after a value on the same line, so
  s = "a" |66|  is "aB"; inside one, a  |  closes it.
  Probe:  >> 0d|'A'| |65| #|'A'| ¶   → 0d65A65  (four engines, 2026-11-24)
*)
base_conversion =
    ( "0x" | "0o" | "0b" | "0d" ) , "|" , expr , "|"   (* the text in that base *)
  | "|" , expr , "|"                                    (* the character (D-25) *)
  ;

(*
  Base conversion: integer literals with explicit radix prefix.
  These are lexed as Integer tokens with the appropriate value.
*)
base_literal =
    "0x" , hex_digits      (* hexadecimal *)
  | "0b" , bin_digits      (* binary *)
  | "0o" , oct_digits      (* octal *)
  | "0d" , { digit }       (* explicit decimal *)
  ;

(*
  A base literal in the ASCII range is a CHARACTER literal, not an Int:
  0d65 == 'A'  is #1  and  0d65 == 65  is #0 .  All four bases spell the same
  character — 0d27, 0x1b, 0o33, 0b11011 are ESC.  This is the written form of
  what  |n|  builds from a code, and  #|c|  reads back (D-25).
*)

(*
  Error check / propagate postfix.
*)
error_postfix =
    "$!"                   (* error check:  expr$!  (returns bool) *)
  | "$!!"                  (* error propagate:  expr$!!  (unwrap or re-raise) *)
  ;

(*
  Error propagate as statement: name$!!
  Dispatched from parse_assignment when $!! follows a plain identifier.
*)
error_propagate_stmt = identifier , "$!!" ;


(* ============================================================
   SECTION 14 — NAVIGATION INDEXING
   ============================================================ *)

(*
  Navigation indexing replaces  arr[i]  for multi-dimensional and ranged access.
  The parser detects which form to use by 2-token lookahead after  [ .

  arr[i>j>k]         — deep scalar: access nested dimension by dimension
  arr[i>j..k]        — flat extract: dimension i, then slice j..k at next level
  arr[p ; q ; r]     — flat extract: multiple independent paths → flat array
  arr[[p,q]]         — flat extract in double-bracket form
  arr[[g1];[g2]]     — structured extract: each group → one inner array
*)
nav_index =
    "[" , nav_path , "]"                  (* single path: Index, DeepIndex, or FlatExtract *)
  | "[" , nav_path , { ";" , nav_path } , "]"  (* multi-path FlatExtract *)
  | "[" , "[" , extract_group , "]" , "]"           (* FlatExtract double-bracket *)
  | "[" , "[" , extract_group , "]" , { ";" , "[" , extract_group , "]" } , "]"  (* StructuredExtract *)
  ;

nav_path = nav_step , { ">" , nav_step } ;

nav_step = nav_atom , [ ".." , nav_atom ] ;  (* range step within a dimension *)

(*
  A step's VALUE decides what it means (v0.0.9): an Int is a position and a
  String is a key, so one nav path walks arrays and dictionaries alike —
  d["x">"y"] reaches through two dictionaries, m[1>2] through two arrays.
*)
nav_atom =
    integer_literal
  | "-" , integer_literal     (* negative index *)
  | string_literal            (* dictionary key (v0.0.9) *)
  | identifier
  | "(" , expr , ")"         (* computed index or key *)
  ;

extract_group = "[" , nav_path , { "," , nav_path } , "]" ;


(* ============================================================
   SECTION 15 — MATCH PATTERNS
   ============================================================ *)

(*
  Patterns are used only inside  ??  match expressions.
  There are NO guard patterns (x? / _?) in the current implementation.  [D03]
  Range patterns accept only integer literals or char literals as bounds.  [D11]
*)
pattern =
    "_"                                    (* wildcard *)
  | string_literal                         (* exact string match *)
  | integer_literal                        (* exact integer *)
  | integer_literal , ".." , integer_literal  (* integer range (inclusive) *)
  | char_literal                           (* exact char *)
  | char_literal , ".." , char_literal    (* char range (inclusive) *)
  | float_literal                          (* exact float *)
  | bool_literal                           (* exact boolean *)
  | "[" , pattern , { "," , pattern } , "]"  (* list pattern (exact length) *)
  | "[" , "]"                             (* empty list pattern *)
  | "<" , addition_expr                   (* less-than comparison pattern *)
  | ">" , addition_expr                   (* greater-than comparison pattern *)
  | "<=" , addition_expr                  (* less-than-or-equal pattern *)
  | ">=" , addition_expr                  (* greater-than-or-equal pattern *)
  | "==" , addition_expr                  (* equality comparison pattern *)
  | "<>" , addition_expr                  (* not-equal comparison pattern *)
  | identifier                             (* variable / containment pattern *)
  | "-" , ( integer_literal | float_literal )  (* a negative number  (v0.0.10) *)
  | "##" , identifier , "(" , identifier , ")"  (* error pattern: binds the message  (v0.0.10) *)
  | pattern , "||" , pattern               (* or-pattern: alternatives, left to right *)
  ;

(*
  Three notes on the rule above, all v0.0.10.

  An IDENTIFIER pattern is a read of that name (GLB-124): it has to exist, and
  inside a named function it cannot be a variable of the file (MEM-2).  Until
  2026-10-11 the type checker did not look at it at all.

  A NEGATIVE NUMBER is a literal pattern (GLB-062):  -1 =>  and  -1.5 => .  A
  parenthesised one —  (3) =>  — is not a pattern.

  The ERROR pattern  ##Kind(m) =>  (GAP-GOL-016) matches an error of that kind
  and puts its message in  m .  It is the only pattern that creates a name, and
  the binding is a birth like  m = … : a visible  m  is assigned, never
  shadowed (MEM-7).  It stands alone in its arm — not inside  ||  and not inside
  a list pattern — and the message is bound, never compared:  ##Kind("text") =>
  is refused.
  Probe:  >> (?? e { ##Κανόνας(m) => m  _ => "x" }) ¶   → regla
*)


(* ============================================================
   SECTION 16 — PRIMARY EXPRESSIONS
   ============================================================ *)

primary_expr =
    literal
  | identifier
  | hot_identifier                         (* name° or °name *)
  | "(" , expr , ")"                      (* grouped expression *)
  | tuple_or_grouped
  | array_literal
  | declared_mix_literal                   (* #[ … ]  (v0.0.9) *)
  | dictionary_literal                     (* #( … )  (v0.0.9) *)
  | match_expr                             (* ?? expr { cases } *)
  | lambda_expr                            (* x -> expr  or  (a,b) -> expr *)
  | terminal_size_expr                     (* >>? — returns (cols, rows) *)
  | data_prefix                            (* ##.  ###  ##!  ##' *)
  | error_construct                        (* ##Kind("message") *)
  | data_wrapped_expr                      (* #|..| #,|..| etc. *)
  | base_literal                           (* 0x  0b  0o *)
  | execute_expr                           (* </ path /> *)
  | bash_exec_expr                         (* <\ args \> *)
  ;

(*
  Grouped expression and positional tuple share the same leading  ( .
  Since v0.0.9 the dictionary does NOT: it is  #( … ) , so the parser no longer
  decides between the two by looking for an  Ident  followed by  ":" .  A bare
  "(" ident ":" … ")" is refused outright — see dictionary_literal below.
  There is no empty tuple: "()" is only ever a zero-parameter lambda's head.
*)
tuple_or_grouped =
    "(" , juxtapose_chain , ")"            (* grouped (single expr) *)
  | "(" , juxtapose_chain , "," , juxtapose_chain , { "," , juxtapose_chain } , ")"  (* positional tuple *)
  ;

(*
  The DICTIONARY has a notation of its own since v0.0.9:  #( … ) .  The bare
  "(" identifier ":" … ")" form is REFUSED ("a dictionary is written `#(…)`") --
  one bracket shape carried two types that behave nothing alike, and the EMPTY
  dictionary forced the split, since "()" cannot also be the empty tuple.
  Keys may be strings as well as identifiers.
*)
dictionary_literal =
    "#(" , ")"                                                   (* empty dictionary *)
  | "#(" , dict_entry , { "," , dict_entry } , ")"
  ;

dict_entry = ( identifier | string_literal ) , ":" , expr ;

(*
  Declared-mixed array (v0.0.9): the same TYPE as array_literal -- [1,2] == #[1,2] --
  and the mark is a statement about intent.  "[…]" is checked for homogeneity,
  "#[…]" is not, and a "#[…]" that turns out homogeneous warns.
*)
declared_mix_literal = "#[" , [ juxtapose_chain , { "," , juxtapose_chain } , [ "," ] ] , "]" ;

array_literal = "[" , [ juxtapose_chain , { "," , juxtapose_chain } , [ "," ] ] , "]" ;

(*
  Execute a Zymbol script file inline.

  The words after the path are the subscript's own command line (GAP-GOL-010,
  v0.0.10):  </ app.zy -L es --list />  hands  ["-L", "es", "--list"]  to the
  subscript's  >< .  They are LITERAL, like the path — nothing in them is
  evaluated — so the reachable program can still be read without running it
  (AGT-3) and  zymbol package  follows the path as before.  With no words the
  subscript inherits its caller's arguments.
  Probe:  o = </ ./sub.zy -L es --list />   with  >< a  >> a ¶  in sub.zy
          → [-L, es, --list]
*)
execute_expr = "</" , path_string , { subscript_word } , "/>" ;
path_string = (* raw file path after </ , whitespace-trimmed *) ;
subscript_word = (* a shell-style word: bare, or quoted to hold whitespace *) ;

(*
  Shell execution: evaluates expressions and concatenates them as a command string.
*)
bash_exec_expr = "<\\" , { expr } , "\\>" ;
bash_exec_stmt  = bash_exec_expr ;    (* when used as a void statement *)

(*
  Expression statement: a function call (or module call) used for its side
  effects only — the return value is silently discarded.
  Also includes error-propagate as a statement: name$!!
*)
expr_stmt =
    function_call_expr
  | identifier , "::" , identifier , "(" , [ call_arg_list ] , ")"  (* module void call *)
  | error_propagate_stmt
  ;


(* ============================================================
   SECTION 17 — LITERALS
   ============================================================ *)

literal =
    string_literal
  | interpolated_string
  | char_literal
  | integer_literal
  | float_literal
  | bool_literal
  | unit_literal
  ;

(*
  Unit literal (v0.0.9): the value of absence, and how a program asks for it.
  Unit was the only type whose value could not be WRITTEN — reachable everywhere
  (a function with no <~, json::decode("null"), a NULL column out of std/db) and
  unspellable, so asking meant taking the type reflection apart.

  "##_" is not a new mark: it was already Unit's type symbol, and already the
  "any kind" mark in  :! ##_ .  Both are the reading "_" has throughout the
  language — the one that is not specified.

  Do not ask by the count: #?'s second field is 0 for FOUR values (Unit, "",
  [] and #()), so a predicate on it answers yes to all four.  Compare instead:
  es_nulo(v) { <~ v == ##_ } .
*)
unit_literal = "##_" ;

(*
  String literal: delimited by double quotes.
  Escape sequences, the same for a String and a Char (D-30):
    \n  \t  \r  \0  \\  \'  \"  \{  \}
  Any other backslash is an error before the program runs: it used to be
  kept without its backslash, so  "\s"  reached grep as  s .  An escape is
  never a way to write a character — there is NO \u{hex} and no \x [D10]:
  a character is typed as it is, or written by its code ( 0x3053 ,  |n| ).
  \{  and  \}  are replaced by sentinel bytes to escape interpolation braces.
*)
string_literal = '"' , { string_char } , '"' ;
string_char =
    (* any Unicode character except  "  and  \ *)
  | escape
  ;
escape = "\\n" | "\\t" | "\\r" | "\\0" | "\\\\" | "\\'" | '\\"' | "\\{" | "\\}" ;

(*
  Interpolated string: a string with  {variable}  substitutions.
  Uses the same escape rules as plain strings.
*)
interpolated_string = '"' , { interpolated_part } , '"' ;
interpolated_part =
    (* literal text characters *)
  | "{" , identifier , "}"    (* variable interpolation *)
  ;

(*
  Char literal: delimited by single quotes, exactly one grapheme cluster.
  Escape sequences: the String's  escape , all of them and nothing else (D-30).
*)
char_literal = "'" , ( char_char | escape ) , "'" ;
char_char    = (* any Unicode grapheme cluster except  '  and  \ *) ;

(*
  Integer literal: decimal digits.  Underscores are allowed as separators.
  Also includes Unicode digit blocks (Devanagari, Bengali, …) when the
  active numeral mode is set.

  The grammar admits any number of digits; the *value* must fall in the
  integer range ±(2^63 - 1), and one outside it is a lexical error
  ("integer literal out of range").  The bound is not a property of the syntax
  but of the language's integer type -- see REFERENCE.md, Numeric limits, and
  zymbol-common/src/num.rs, which every engine implements.
*)
integer_literal = digit , { digit | "_" } ;

(*
  Float literal: integer part, dot, fractional part.
*)
float_literal = digit , { digit } , "." , digit , { digit } ;

(*
  Boolean literal: #1  (true)  or  #0  (false).
  Unicode digit equivalents are also accepted when a numeral mode is active.
*)
bool_literal = "#1" | "#0" ;

digit = "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" ;
hex_digits = hex_digit , { hex_digit } ;
hex_digit  = digit | "a" | "b" | "c" | "d" | "e" | "f"
                   | "A" | "B" | "C" | "D" | "E" | "F" ;
bin_digits = ( "0" | "1" ) , { "0" | "1" } ;
oct_digits = ( "0".."7" ) , { "0".."7" } ;


(* ============================================================
   SECTION 18 — IDENTIFIERS AND HOT NOTATION
   ============================================================ *)

(*
  Plain identifier: starts with a letter or Unicode symbol (not a digit,
  whitespace, or known operator character), continues with letters, digits,
  underscores, or further Unicode symbols.
  An underscore alone  _  is the wildcard token, not an identifier.
*)
identifier = id_start , { id_continue } ;

id_start    = letter | unicode_symbol_char ;
id_continue = letter | digit | "_" | unicode_symbol_char ;

(*
  Both are LEXICAL terminals, decided by one function pair and no other:
  Lexer::is_ident_start / Lexer::is_ident_continue (zymbol-lexer/src/lib.rs:422,444),
  which the semantic analyser and the LSP defer to rather than re-derive.

  The real rule is stated by EXCLUSION, which is wider than "letter or symbol"
  and is why it takes every script without a list of scripts:

    is_ident_start(c)     '_', or c.is_alphabetic(), or — for emoji and other
                          symbols — any c that is NOT whitespace, NOT a digit in
                          ANY of the 69 numeral blocks, and NOT an operator char
    is_ident_continue(c)  c.is_alphanumeric() or '_', or any c that is NOT
                          whitespace and NOT an operator char

    operator chars        > < = ! + - * / % ^ & | ? : . , ; ( ) [ ] { } @ ~ # $ ¶ \

  So 漢字, देवनागरी and ελληνικά are ordinary identifiers because they are
  alphabetic; Klingon pIqaD (CSUR U+F8D0–F8FF, category Co) qualifies through the
  exclusion clause; and the apostrophe inside a word — which tlhIngan Hol needs
  for mI' — continues an identifier because it is neither whitespace nor an
  operator character.  Verified: `f(mI') { <~ mI' }` returns 7.

  Rule: never re-derive "is this an identifier character?" locally.  There is
  one answer and it lives in the lexer (HLZ-KL-001, where a narrower local copy
  cost hover, completion and a false "unused variable").
*)
letter              = (* c.is_alphabetic() — any Unicode letter *) ;
unicode_symbol_char = (* the exclusion clause above; see the lexer *) ;

(*
  Hot identifiers carry the ° (DEGREE SIGN, U+00B0) prefix or suffix.
  They are used to anchor accumulator variables above the nearest loop scope.

    name°   — postfix hot  (HotIdent token):  lexed as a single token
    °name   — prefix hot   (PreHotIdent token):  also a single token

  Both forms are valid as an expression (RHS) or as an assignment LHS.  [C05]
    name°  anchors to the nearest enclosing @ scope (dies with the loop).
    °name  anchors to the scope ABOVE the nearest @ (survives the loop) —
           e.g.  total = °total + item  inside a loop.
*)
hot_identifier = identifier , "°" | "°" , identifier ;


(* ============================================================
   SECTION 19 — COMMENTS
   ============================================================ *)

(*
  Line comment: everything from  //  to end of line.
  Block comment: everything between  /*  and  */.  Nestable: inner  /* */  pairs
  are tracked and must be balanced before the outer comment closes.
  Comments are stripped during lexing and do not produce tokens.
*)
line_comment  = "//" , { (* any character except newline *) } ;
block_comment = "/*" , { block_comment | (* any character *) } , "*/" ;


(* ============================================================
   SECTION 20 — OPERATOR SUMMARY (REFERENCE)
   ============================================================ *)

(*
  Symbolic operator reference — all recognized multi-character tokens.

  OUTPUT
    >>          basic output (0 or more items)
    >>|         TUI block
    >>~         positioned output
    >>!         clear screen
    >>?         terminal size (expression, not statement)  [D02]

  INPUT
    <<          string input
    << ##.      typed input: Float        (##.(T,D) decimal-validated)   (v0.0.7)
    << ###      typed input: Int          (###(N) max digits)            (v0.0.7)
    << ##"      typed input: String       (##"(N) max chars)             (v0.0.7)
    << ##'      typed input: Char (exactly one character)                (v0.0.7)
    <<|         blocking key input
    <<|?        non-blocking key input

  CLI
    ><          CLI args capture

  ARITHMETIC
    +  -  *  /  /!  %  ^ binary arithmetic (^ right-associative)
    +  -  !               unary operators

  COMPARISON
    ==  <>  <  >  <=  >=

  LOGICAL
    &&  ||

  ASSIGNMENT
    =   :=   +=  -=  *=  /=  %=  ^=   ++  --

  RANGE
    ..            exclusive-start, inclusive-end range
    ..:step       range with step

  COLLECTION $-operators
    $#   $+   $+[  $-   $-[  $--   $?   $??  $~~  $/   $*   $~
    $[   $>   $|   $<   $^+  $^-   $^   $++

  COLLECTION LITERALS
    [ … ]       array, homogeneous and checked
    #[ … ]      array whose mix of element types is DECLARED (v0.0.9)
    ( … )       positional tuple, immutable.  There is no empty tuple.
    #( … )      dictionary; #() is the empty one (v0.0.9)

  ERROR
    $!   $!!

  TYPE / DATA
    ##.  ###  ##!   #|  #,|  #^|  #.N|  #!N|   #?
    ##_         the Unit literal, and the wildcard error kind in  :! ##_  (v0.0.9)

  TYPE SYMBOLS — what  x#?  answers in its first field (verified 2026-09-07)
    ###  Int      ##.  Float    ##"  String   ##'  Char    ##?  Bool
    ##]  Array    ##[  declared mix   ##)  tuple   ##(  dictionary
    ##() named function          ##-> lambda
    ##_  Unit     ##Kind  an error, whose symbol IS its kind (##IO, ##Key, …)

    Note the collision worth knowing: "##(" is the DICTIONARY and "##()" — with
    the closing paren — is a named FUNCTION.

  MODULE
    <#   #>   ::   =>

  CONTROL
    ?    ??    @    @:label   @!   @>   @~
    !?   :!    :>

  STRING
    $~~  $/  $*  $++  $??

  PIPE
    |>

  LAMBDA
    ->

  MATCH
    =>

  NAVIGATION INDEX
    >   (dimension separator inside [...])
    ;   (path separator inside [...])

  BASE LITERALS
    0x  0o  0b  0d   — and in the ASCII range these are CHARACTER literals:
                       0d65 == 'A' is #1, 0d65 == 65 is #0

  MISC
    ¶   \\   \   <~   ~   °
    </ />   <\ \>
    <~ at the top level of a file is the program's EXIT STATUS (v0.0.9)

  NUMERAL MODE
    #09#  (any Unicode digit-block 0 and 9 in the same block)
*)

(* ============================================================
   SECTION 21 — NOT IMPLEMENTED (reference)
   ============================================================ *)

(*
  The following constructs appear in earlier EBNF drafts or ROADMAP but are
  NOT present in the current parser:

  [NI01] Post-condition loop  ~>  — DISMISSED 2026-06-12: will not be
         implemented; the idiom is an infinite loop with a trailing break
         ( @ { body  ? !cond { @! } } ). The  ~>  symbol remains unoccupied.
  [NI02] Match multi-value arms  pattern => (a, b)  — single value only
         (list containment  [a, b] => v  covers the use case since v0.0.4)
  [NI03] Match binding  pattern as name  — DISMISSED 2026-06-12: will not be
         implemented; bind the value before the match instead.
  [NI04] Lambda $!!  as a standalone HOF  — $!! is postfix on an expr, not HOF
  [NI05] Dict / map literal — IMPLEMENTED in v0.0.9, spelled  #( key: val ) ,
         not the  #{ … }  of this old note.  The empty one is  #() , and the
         bare  ( key: val )  is refused.  See dictionary_literal above.
  [NI06] First-class function composition  :.  — not implemented
  [NI07] Sum types / variant constructors — not implemented
*)

(* ============================================================
   SECTION 22 — RETIRED OPERATORS (reference)
   ============================================================ *)

(*
  The following operators existed in earlier versions but are no longer
  accepted by the current parser:

  [R01] $++[i]  bracket form of string insert — replaced by  $++ pos : sub
  [R02] $--[pos:count]  positional remove — now  $-[pos:count]
  [R03] <=  as import/export alias separator — replaced by  =>  only   [D12]
  [R04] @@label  loop label — replaced by  @:label               [D09]
  [R05] _?  guard pattern in match — removed                      [D03]
*)
```
