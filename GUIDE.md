# Zymbol-Lang — Language Guide

> **Authoritative reference** — all examples verified empirically on both execution modes:
> `zymbol run` (register VM, the default since v0.0.11) and `zymbol run --tw` (tree-walker).
> If a construct is not documented here, it may not be implemented.

**Interpreter version**: v0.0.11
**Test coverage**: every annotated example below is executed by `zyquality/docs/guide_verify.py`.
The language itself is graded on the corpus by `zyq suite`, where `zyquality/corpus.toml` — not a
marker inside the file — says which engine may be judged on which file, and why not.

**New in v0.0.11**: the register VM is the default engine, and `--tw` asks for the tree-walker
([§1](#1-running-programs)); `zymbol run --deny` refuses a program that can reach a denied effect
before any of it runs, `zymbol check --effects` lists that surface, and `zymbol run --timeout`
stops a program after so many seconds ([§1](#1-running-programs)); a value placed in `<\ … \>`
reaches the shell as one quoted word ([§19](#19-shell-integration)); `zymbol check` warns about a
read that `\ x` has certainly destroyed ([Variable Lifecycle](#variable-lifecycle)) and about a
`??` that may find no arm ([When no arm matches](#when-no-arm-matches)); a range or a comparison
inside a list pattern means what it means in an arm ([List Patterns](#list-patterns)); a unary
applies to its operand with its postfix, so `-v[1]` is `-(v[1])` ([Arithmetic](#arithmetic));
more than 10 000 active calls is a catchable `##Depth` ([§16](#16-error-handling));
`random::semilla(n)` repeats a run, and `std/net` takes a time limit per request and per process
([§17](#standard-library-modules-std)); a dictionary literal that writes a key twice is refused
([§12b](#12b-dictionaries)); and a negative integer written in a base carries its sign in front,
`-0x00FF` ([§18b](#18b-numeral-modes)). The rest of the release is speed and memory: what each
operation costs, measured and brought down, without changing what a program means.

**New in v0.0.10**: `##Kind("…")` builds an error value and `##Kind(m) =>` reads its message
back ([§7](#error-patterns--kindm), [§16](#16-error-handling)); `##'expr` turned an Int code point
into its Char, until v0.0.12 replaced it with `|n|` ([Base Literals](#base-literals-and-conversions)); a subscript takes its own arguments, and `zymbol run --keys`
tests a full-screen program without a terminal ([§3b](#testing-a-full-screen-program--zymbol-run---keys));
a named function sees only its parameters ([§9](#function-scope)); an output parameter is the
caller's variable, lent ([§9](#output-parameters-)); a condition is a Bool and nothing else
([§6](#a-condition-is-a-bool)); a block lambda that ends without `<~` gives `##_`
([§10](#block-lambda-explicit-return)); the dictionary pattern is written `#(…)` on both sides of
`=` and in a loop head ([§11b](#dictionary-destructuring)); a named function can be a `??` pattern and a module
alias is never a value ([§7](#ident-patterns)); `zymbol run --count` says what a program
cost in exact units ([§1](#1-running-programs)); and `$^` is a stable sort.

**New in v0.0.9**: `##_`, the Unit literal ([§5](#the-unit-value)); the dictionary gets a
notation of its own, `#(…)`, and `#?` tells the four collections apart — `##]` `##)` `##(` `##[`
([§12b](#12b-dictionaries), [§Type Metadata](#type-metadata-expr)); `std/time`, the clock and the
civil calendar ([§17](#standard-library-modules-std)); the chained index `m[i][j]` is refused for
reading as well as writing ([§11c](#refused-chained-arrij)); a top-level `<~` is the program's exit
status ([§3](#3-output-and-input)); `Int` is a 64-bit integer, fail-closed in every engine
([§2](#2-data-types)); a module must declare what it exports ([§17](#17-modules)); `@ <expr>` takes
a count or a condition and never a truthy value ([§8](#8-loops)); and `#|c|` reads a digit in any of
the 69 supported scripts, while `#,` and `#^` write theirs in the active one ([§18b](#18b-numeral-modes)).

**New in v0.0.8**: `std/term` (terminal display metrics — column-accurate `width`, padding
and truncation), `##!` on a `Char` (its Unicode code point — `#|c|` since v0.0.12), match or-patterns
(`'p' || 'P' => …`, alternatives in one arm), `.zyp` packages
([§ Distributing a Multi-File Program](#distributing-a-multi-file-program-zyp)), and
automatic destruction at last use (auto-free — unobservable; it only lowers peak memory).
See [§17 Standard Library Modules](#standard-library-modules-std).

**New in v0.0.7**: typed/validated input (`<< ##.(5,2) "p" var`, see [§3 Input](#input-)) and
native standard-library modules `std/json`, `std/io`, `std/net`, `std/db` (see
[§17 Standard Library Modules](#standard-library-modules-std)). v0.0.6 added `std/math` and
`std/random`.

See also: [REFERENCE.md](REFERENCE.md) — limitations, error taxonomy, symbol table  
See also: [IMPLEMENTATION.md](IMPLEMENTATION.md) — EBNF grammar, coverage status, TW/VM internals

---

## Table of Contents

0. [Design Philosophy](#0-design-philosophy)
1. [Running Programs](#1-running-programs)
1b. [Lexical Structure](#1b-lexical-structure)
2. [Data Types](#2-data-types)
3. [Output and Input](#3-output-and-input)
3b. [TUI Primitives](#3b-tui-primitives)
4. [Variables and Constants](#4-variables-and-constants)
5. [Operators](#5-operators)
6. [Control Flow](#6-control-flow)
7. [Match](#7-match)
8. [Loops](#8-loops)
9. [Functions](#9-functions)
10. [Lambdas and Closures](#10-lambdas-and-closures)
10b. [Evaluation Order and Capture Semantics](#10b-evaluation-order-and-capture-semantics)
11. [Arrays](#11-arrays)
11b. [Destructuring Assignment](#11b-destructuring-assignment)
11c. [Multi-dimensional Indexing](#11c-multi-dimensional-indexing)
12. [Tuples](#12-tuples)
12b. [Dictionaries](#12b-dictionaries)
13. [Strings](#13-strings)
14. [Higher-Order Functions](#14-higher-order-functions)
15. [Pipe Operator](#15-pipe-operator)
16. [Error Handling](#16-error-handling)
17. [Modules](#17-modules)
18. [Data Operators](#18-data-operators)
18b. [Numeral Modes](#18b-numeral-modes)
19. [Shell Integration](#19-shell-integration)
20. [Verified Examples](#20-verified-examples)

---

## 0. Design Philosophy

### Origin: An Esolang That Grew

Zymbol started as an **esoteric programming language** — a small, experimental construct with a single guiding question: *what happens if you remove every word from a programming language?* No `if`, no `while`, no `function`, no `return`. Nothing borrowed from English or any other natural language. Just symbols.

That constraint was minimalist by design, in the tradition of esolangs: a tight idea taken seriously, with no ambition beyond exploring whether it worked. The original publication is on [esolangs.org](https://esolangs.org). It was a toy with a point.

Then the idea grew — like a little monster. Not because features were added for their own sake, but because the founding constraint turned out to have more depth than expected. Once you commit to "no words", you discover that symbols can carry consistent meaning across very different contexts (`_` is always non-binding, `#` is always meta-level), and that Unicode support is not an afterthought but a natural consequence of the same principle. The language kept growing as each piece clicked into place.

**The founding question**, now stated plainly: notation travels further than vocabulary. Mathematics writes `∑` and `∫`; a musical stave fixes pitch and duration in a single mark; a road sign is read correctly at speed by a driver who has never studied the local language. None of these replace words or compete with them — they sit *beside* language, and the same mark carries the same meaning to everyone who has learned the notation. A language built entirely from marks inherits that property.

Removing words from the grammar entirely is what makes it available. A symbol carries no etymology. `?` does not say *if* in English — it says *condition* in the visual grammar of the program. A developer writing `? edad >= 18` and one writing `? age >= 18` are doing exactly the same thing, and neither is translating.

The practical result: any human language can be the *native* language of a Zymbol program. Spanish with full accents (`función`, `índice`), Devanagari (`सक्रिय`, `फलन`), Arabic (`متغير`, `دالة`), Korean (`변수`, `함수`), and yes — Klingon pIqaD for the ones who want to program in the language of the Empire. The digit block is registered (CSUR U+F8F0–U+F8F9) and the interpreter supports it completely. No judgment. It is the logical endpoint of the principle.

This is **not** a reaction to APL or J or K. Those languages are dense because they optimize for mathematical array notation. Zymbol is dense because it refuses to reserve any identifier for the runtime. The convergence in symbol count is incidental; the motivations are orthogonal.

### Symbolic Minimalism, Not Minimal Language

Zymbol is no longer a small language. It has arrays, tuples, closures, modules, HOFs, pattern matching, a pipe operator, shell integration, 69 Unicode numeral scripts, and multi-dimensional indexing. The esolang became a general-purpose language.

What remained minimal is the **mechanism of growth**: every new construct is expressed through existing symbols, or through a new symbol that the programmer learns once and recognizes everywhere. No construct ever borrows a word from any natural language. The constraint is not "few features" — it is "no vocabulary debt to any human tongue."

The measure of Zymbol's minimalism is: *can this new construct be expressed with existing symbols, or does it require coining a new one?* If the answer is "new symbol", it enters the grammar reluctantly, with a clear consistent meaning. That discipline is the minimalism. The feature count is a separate axis.

### Symbolic Coherence: Shared Meaning, Similar Spirit

Zymbol does not enforce one symbol per concept. Instead, a symbol may appear in multiple contexts **when the underlying spirit is the same**. The reader learns the symbol's character once and recognizes it across uses.

**`_` — the non-binding marker**

`_` always means *"this position does not matter / is not bound"*:

| Context | Example | Meaning |
|---------|---------|---------|
| else branch | `_ { }` | default case — no condition binds |
| else-if | `_? x > 0 { }` | else-if — extends the non-binding chain |
| wildcard in match | `?? x { _ => "other" }` | catch-all arm — value not bound |
| destructuring ignore | `[a, _, c] = arr` | middle element not bound |
| pipe placeholder | `x \|> f(_, 2)` | position of piped value in args |
| unused variable prefix | `_i:1..5` | iterator declared but not used in body |

All are the same idea: *this slot is intentionally left unbound*.

**`#` — the meta-level marker**

`#` marks constructs that operate at the **meta level** — above individual values:

| Context | Example | Meaning |
|---------|---------|---------|
| Boolean literals | `#1` / `#0` | typed truth values (not integers) |
| Type reflection | `x#?`, `##->`, `###`, `##.` | inspect the type of a value; type symbols are pure symbol sequences |
| Precision / cast | `#.2\|x\|`, `##.x`, `###x` | numeric transformations at the type boundary |
| Module declaration | `# calc` | names the file as a module (meta-identifier) |
| Module export | `#> { }` | declares the public surface of a module |
| Module import | `<# ./calc => c` | brings a module into scope |
| Numeral mode | `#०९#` | switches output digit script |

Types, modules, and numeral modes share `#` because all three are about *what something is or how it is represented*, not *what value it holds*.

### Self-Referential Grammar

Zymbol's symbolic vocabulary is its own. The symbols have no external standard to conform to — their meaning is defined by the language itself and built up through consistent use. A programmer learns Zymbol by reading Zymbol, not by mapping it onto another language.

This creates an initial learning curve. It also means the language can evolve its symbol system with full internal consistency: there is no inherited word vocabulary — English or otherwise — that a new construct has to stay compatible with.

### The Numeral Modes as Proof of Concept

The 69 Unicode digit scripts (`#०९#` Devanagari, `#٠٩#` Arabic-Indic, `#๐๙#` Thai, `#𝟎𝟗#` Mathematical Bold, Klingon pIqaD, and 64 others) are not a curiosity. They are the most explicit demonstration of the founding principle: a program written entirely in Devanagari — identifiers, literals, output — is a first-class Zymbol program. No special mode, no pragma, no flag. That is what "no hegemony" means in practice.

---

## 1. Running Programs

```bash
zymbol run program.zy              # register VM (the default since v0.0.11)
zymbol run --tw program.zy         # tree-walker (canonical, best error messages)

zymbol --help
zymbol run --help
```

**When to use each mode:**
- **Tree-walker**: canonical behavior, descriptive error messages, debugging
- **VM**: the default, and production. There is no single speedup factor — 1.4–6× the tree-walker on the
  `zyquality/bench/` microbenchmarks, 4.1× on a 19×19 go game and 11–13× on Chaturanga's
  alpha-beta search, where per-frame and per-scope cost dominates. Quote the workload, and
  re-measure before quoting: these are the interpreter of the day.

Both modes produce **identical output** on the full parity suite
(`zyq consensus --engines zytw,zyvm` in `zyquality/`, which `tests/scripts/vm_compare.sh`
wraps; of 714 corpus files 708 agree and **0 diverge** as of 2026-10-25, the remaining 6 excused
for every engine by a reason in `corpus.toml`).

**What a program cost — `zymbol run --count`.** After the program ends, one line on
stderr says what it cost, in units that do not depend on the machine:

```text
$ zymbol run --vm --count programa.zy
count  steps=124026  calls=4000  allocs=20624  bytes=3006621  copied=0
```

| | |
|---|---|
| `steps` | the engine's own unit of work: a bytecode instruction in the VM, a statement executed or an expression evaluated in the tree-walker. **Not comparable between the two** |
| `calls` | calls of a function or a lambda |
| `allocs`, `bytes` | requests to the allocator and their total size, for the whole run — reading and compiling the program included |
| `copied` | elements duplicated because a collection being written had another owner |

The same program gives the same five numbers on every run, which a clock does not: time
moves by tens of percent on a program that lasts 20 ms. So the way to ask whether
something is linear is to run it at two sizes and divide — ×4 the input and ×4.00 the
steps is linear, ×16 is quadratic. `steps` alone would miss the commonest cause:
writing into a shared collection is one step at any size, and it is `copied` and `bytes`
that grow. `zyquality/cost/` asserts these ratios for the cases it holds.

**What a program may do, and for how long — `--deny`, `check --effects`, `--timeout`**
(v0.0.11). Nothing is limited unless whoever runs the program asks:

```bash
zymbol check --effects programa.zy      # every effect it can reach, with file and line
zymbol run --deny net,shell programa.zy # refused before any of it runs if it reaches one
zymbol run --timeout 10 programa.zy     # stopped after 10 s of wall clock, exit status 124
```

```text
$ zymbol check --effects programa.zy
effects of programa.zy:
  net     programa.zy:1  <# std/net
  shell   programa.zy:2  <\ … \>
```

The effects are `io`, `net`, `db`, `time`, `random`, `mem` (the `std/` modules), `shell` (`<\ \>`),
`sub` (`</ />`), `stdin` (`<<`, `<<|`) and `argv` (`><`). `--deny` reads every file the entry
imports or runs before deciding, so an effect hidden in a module or a sub-script is refused
too, and a file it cannot read is refused, since nothing can say what it would do.
`--timeout` stops a loop, a recursion, a wait or a blocked command alike, ends the commands
`<\ \>` started with it, and cannot be caught by the program: the limit belongs to whoever
runs it.

**How much memory a program may take** (v0.0.12). Memory, unlike time, is always watched:
a program that grows without end used to take every byte of RAM and swap of the machine
before anything stopped it — on a Raspberry Pi, a reboot. Since v0.0.12 the engine reads
what the system can still give while the program grows, and a program that would leave
the system with less than a **reserve** meets a `##Memory` error that `!?` catches
([§16](#16-error-handling)); what it cannot foresee stops with `error: out of memory` and
exit status 1, never with the system's own collapse.

```bash
zymbol run --max-memory 2GiB programa.zy   # no more than 2 GiB for this program
```

The reserve is the larger of 256 MiB and 10 % of the RAM, unless an administrator writes
otherwise in `/etc/zymbol/zymbol.toml` (on Windows `%ProgramData%\Zymbol\zymbol.toml`):

```toml
[memory]
reserve     = "10%"      # of the RAM, or a size: "800MiB"
reserve_min = "256MiB"
swap        = false      # true: free swap on disk counts (zram never does: it is RAM)
max         = "4GiB"     # optional: no program may use more
```

A user's `~/.config/zymbol/zymbol.toml`, the variables `ZYMBOL_MEMORY_RESERVE`,
`ZYMBOL_MEMORY_RESERVE_MIN`, `ZYMBOL_MEMORY_SWAP`, `ZYMBOL_MEMORY_MAX` and `--max-memory`
can only **tighten** what an administrator's file sets. Not counted, the swap is still no
way round the reserve: what the system pays with it while a program grows — the kernel
keeps memory "available" by writing pages out to disk — is taken out of what is available.
A container's limit (cgroup v2), a
Windows job's and `ulimit -v` are read too, as the program's own limit: inside one, the
program may come within an eighth of it. A file that cannot be read stops `zymbol` with
status 2 before anything runs. `std/mem` gives a program the same numbers
([§17](#standard-library-modules-std)). An executable made by `zymbol build` is watched the
same way. A command run with `<\ … \>` is another process: it inherits `ulimit` and the
container, not the reserve nor `--max-memory`.

> Since v0.0.12 (D-35; `zymbol-design/MEMORY_LIMITS.md`).

**Diagnostic tiers.** The same analyzers back every entry point, with one
deliberate difference in coverage:

| Tier | Reports |
|------|---------|
| `zymbol run` | Fatal errors (semantic + type) and usage warnings (unused variables, type mismatches) — then executes. Module problems surface at import time. |
| `zymbol check` | Everything `run` reports **plus** static module analysis (E001/E002/E009, export validation) and ambiguous-lifetime warnings, without executing. |
| LSP (editor) | Same findings as `check`, as you type. On files with parse errors the editor keeps analyzing the recovered AST (so it may show advisory warnings where `check` stops at the parse error). |

---

## 1b. Lexical Structure

### Source Encoding

Zymbol source files are UTF-8. All Unicode scripts are supported in identifiers, string literals, and numeral literals. Grapheme clusters are tracked for accurate error positions.

### Identifiers

An identifier is written with the characters the language does not need for
something else. It begins with any character that is not whitespace, not a
digit, not one of the operator characters, and not invisible; after the first
character, digits are allowed too.

```
identifier ::= start continue*
start      ::= any character that is not whitespace, a digit, an operator
               character, or invisible
continue   ::= start | digit | ZWJ | ZWNJ
operator   ::= one of  > < = ! + - * / % ^ & | ? : . , ; ( ) [ ] { } @ ~ # $ ¶ \
               and the backtick, which names nothing and is no operator either
invisible  ::= a Unicode format (Cf) or control character — U+00AD, U+200B,
               U+200F, U+2060, U+FEFF and the rest of that table
```

All scripts are allowed: `camelCase`, `snake_case`, `PascalCase`, `café`, `αβγ`,
`変数`, `متغير` are all valid identifiers, and so is any visible symbol the
language has no token for — `€precio`, `a±b`, `§total`, `_🔑`.

Four edges are decided rather than accidental:

- **An invisible character is not a letter.** A zero-width space or a soft
  hyphen inside a name is refused, and the diagnostic names it by code point
  (`unexpected character: U+200B`) rather than quoting a character that would
  show the reader nothing.
- **ZWJ (U+200D) and ZWNJ (U+200C) are allowed inside a name**, never at its
  start: Devanagari, Persian, Kannada, Telugu and Sinhala need them to spell a
  word correctly, and a name is a word.
- **A byte order mark is skipped when it is the first character of the file**,
  as editors on Windows write it. Anywhere else it is an ordinary invisible
  character, and therefore an error.
- **A name is read in NFC**, Unicode's canonical composition. `й` can be typed
  as one code point (U+0439) or as `и` followed by a combining breve
  (U+0438 U+0306), and `ệ` with its two marks in either order; each is one
  letter, so each spelling names the same variable, function, parameter, label,
  module alias or error kind. Only canonical equivalence counts: `ﬁ` and `fi`,
  or `x²` and `x2`, look different and are different names. Strings are data
  and keep what was written — `"й"` typed decomposed has length 2 — and so does
  a module path, which names a file: `<# ./ёж => m` looks for the file spelled
  the way the path is (D-20).

  ```zymbol
  й = 2          // typed и + U+0306
  >> й ¶         // typed U+0439 → 2
  ```

  Names that only *look* alike stay different: the Latin `a` and the Cyrillic
  `а` are two variables. An editor says so — the language server and the
  playground's problems panel warn when two names of one file have the same
  confusable skeleton of Unicode (UTS #39) and are not the same name, as
  `'а' looks like 'a' (line 1), a different name: it has U+0430 where 'a' has
  U+0061`. `zymbol check` and `zymbol run` say nothing, so a program that mixes
  scripts on purpose is never refused or nagged at in a terminal (D-21).

Identifiers must not collide with symbolic operators (e.g., `$>`, `@`, `?` are
not identifiers). The quotes and `°` are read before a name begins, so they
do not appear in one either.

### Comments

```
// single-line comment — extends to end of line

/* multi-line comment
   can span multiple lines
   /* nesting is supported */
   still inside the outer comment */
```

Both forms are preserved by the formatter. There are no doc-comments.

### Whitespace

Whitespace (spaces, tabs, newlines) is **not significant** as a token separator — operators and identifiers may appear adjacent to each other without spaces. Newlines do not terminate statements; all statements must be explicitly terminated.

`@n { … }` is `@ n { … }`: a loop that goes round `n` times. A loop label is written with a colon, `@:label` ([§8](#8-loops)), and `@:`, the name and a closing `!` or `>` are one token, with no space inside.

### String Literals

String literals are delimited by double quotes `"..."`.

**Escape sequences:**

| Escape | Result |
|--------|--------|
| `\n`   | newline (U+000A) |
| `\t`   | horizontal tab (U+0009) |
| `\r`   | carriage return (U+000D) |
| `\0`   | the character of code 0 (U+0000) |
| `\\`   | backslash |
| `\'`   | single quote |
| `\"`   | double quote |
| `\{`   | literal `{` (suppresses interpolation) |
| `\}`   | literal `}` |

A Char takes the same escapes, and any other `\X` is an error before the program runs, in
both. A backslash meant for another program — grep's `\s`, the shell's `\*` — is written
`\\`: before v0.0.12 a String dropped the backslash of an escape it did not know without a
word, and `"grep -c '^\s*//'"` reached grep as `^s*//` (D-30).

```zymbol
>> "grep -c '^\\s*//' f.zy" ¶                      // → grep -c '^\s*//' f.zy
```

There are no Unicode escape sequences (`\u{…}`, `\x…`), on purpose: an escape is for what
cannot stand in a literal as it is, never a way to write a character. Any character is typed
as it is — `"Привет"`, `'こ'` — or written by its code, `0x3053` or `|n|`.

**String interpolation:**

Embed variable values directly in a string with `{varname}`:

```
name = "Alice"
>> "Hello, {name}!" ¶       // Hello, Alice!
```

Only a simple identifier is allowed inside the braces — expressions must be
assigned to a variable first. "Identifier" means exactly what it means
everywhere else in the language: any Unicode letter, `_`, and any non-operator
symbol, including scripts outside the letter categories. A name written in
kanji, in Hangul, in Private Use Area glyphs such as pIqaD, or with an emoji
interpolates like any other.

```zymbol
整 = 7
>> "kanji: {整}" ¶              // kanji: 7
```

> Before v0.0.8 this position used a narrower rule than the lexer's, so a
> program whose identifiers were valid everywhere else could still fail to
> interpolate them.

**The name has to exist.** `{name}` is read exactly as `name` alone would be:
a name that is nothing — not a variable, a function or a module alias — is a
static error, and so is a file variable interpolated inside a function (a
function is a self-contained space). That holds in every string and in the
prompt of `<<`. A literal brace is written `\{`.

```text
>> "total: {totla}" ¶      error: undefined variable 'totla' in string interpolation
>> "\{totla}" ¶             prints {totla}
```

> Until 2026-09-15 an undefined name stayed in the output as its own spelling,
> in every engine and with no diagnostic: a typo printed `{totla}`.

### Numeric Literals

Integer literals may use any Unicode digit script, but a single literal must use one script consistently:

```
x = 42         // ASCII digits
y = ४२         // Devanagari digits — same value
```

Floating-point literals use ASCII decimal notation: `3.14`, `2.5e10`.

Character literals use single quotes: `'a'`, `'\n'`, `'\t'`. Numeric character codes: `0x41` (hex), `0b01000001` (binary), `0o0101` (octal), `0d65` (decimal).

Boolean literals: `#1` (true), `#0` (false).

### Explicit Newline Tokens

Zymbol has two ways to emit a newline in output — both produce a literal newline character in the program's output stream, not in the source:

- `¶` (pilcrow, U+00B6) — newline token
- `\\` (double backslash) — alternative newline token

### Reserved Symbols

Zymbol has no words in its grammar — no reserved English words, and none in any other language. All control-flow, I/O, and type constructs use symbolic operators. The complete operator set is listed in §21.

The following identifiers have conventional meaning but are not reserved: `_err` (caught error in `:!` blocks).

---

## 2. Data Types

### Value Types

| Type | Literal / source | `#?` symbol | Notes |
|------|-----------------|-------------|-------|
| Int | `42`, `-7` | `###` | 64-bit integer: ±(2⁶³ − 1). Leaving the range is a `##Range` error — see [The number model](#the-number-model) |
| Float | `3.14`, `1.5e10` | `##.` | IEEE-754 double. Scientific notation supported; overflow yields `inf`, which is a value |
| String | `"text"` | `##"` | Interpolation: `"Hello {name}"` |
| Char | `'A'` | `##'` | Single Unicode character |
| Bool | `#1`, `#0` | `##?` | NOT numeric — `#1` ≠ `1` |
| Array | `[1, 2, 3]` | `##]` | Homogeneous (same type) |
| List | `#[1, "dos"]` | `##[` | An array holding more than one type — the same type as `[…]`, see below |
| Tuple | `(a, b)` | `##)` | Positional, immutable |
| Dictionary | `#(x: 1, y: 2)` | `##(` | Keyed, mutable; `#()` is the empty one |
| Function | named function ref | `##()` | First-class since v0.0.4; display `<funct/N>` |
| Lambda | `x -> x * 2` | `##->` | Lambda definition symbol; display `<lambd/N>` |
| Error | _(runtime value)_ | `##<Kind>` | Type IS the kind: `##Index`, `##Div`, `##IO`, … |
| Unit | `##_` | `##_` | The absence of a value: returned by a function with no `<~`, produced by `json::decode("null")`, and what a `NULL` column arrives as. Displays as nothing on its own and as `()` inside a collection |

### The number model

Zymbol has two numeric types and one rule each.

**`Int` goes from −9223372036854775807 to 9223372036854775807**, that is
±(2⁶³ − 1). Leaving that range — by arithmetic, by a literal, or by a cast — is a
`##Range` error. It is never a wrapped value, never a rounded one, and never a
silent promotion to `Float`.

```zymbol
>>(10 ^ 20) ¶                    // ✗ integer overflow: 10 ^ 20
>>(9223372036854775807 + 1) ¶    // ✗ integer overflow: 9223372036854775807 + 1
>>(9223372036854775808) ¶        // ✗ integer literal out of range
>>(###1.0e300) ¶                 // ✗ integer overflow: ### cannot represent this float
```

It is an ordinary catchable error, so a program that expects to reach the edge
can say so:

```zymbol
!? {
    x = 10 ^ 20
} :! ##Range {
    >> "too large" ¶             // → too large
}
```

It is *one* rule: every engine holds the whole range exactly, the browser's
included, so an integer means the same thing in all of them.

Negation is total: the range is symmetric, so `-x` is the one integer operation
that can never overflow. The price is one value: −2⁶³, which an `i64` has, is not
an `Int`.

*An `Int` is compared with a `Float` exactly.* Neither is rounded to look like the
other, although a `Float` holds only some of the integers past 2⁵³. An operation
between the two does give a `Float`, the nearest one:

```zymbol
n = 9007199254740993              // 2⁵³ + 1: no Float holds it
>>(n == 9007199254740992.0) ¶     // → #0
>>(n > 9007199254740992.0) ¶      // → #1
>>(n * 1.0) ¶                     // → 9007199254740992
```

> Since v0.0.13 (D-03, D-16). Before, the range was ±(2⁵³ − 1), the integers a
> double holds exactly, and `n` was refused as a literal.

**`Float` is an IEEE-754 double**, and keeps IEEE-754 semantics — all of them,
not just the arithmetic.

*Overflow yields `inf`, which is a value, not an error.* The format has an
infinity, so nothing is lost by reaching it:

```zymbol
>>(1.0e308 * 10.0) ¶      // → inf
>>(-1.0e308 * 10.0) ¶     // → -inf
>>(1.0e-308 / 1.0e308) ¶  // → 0
>>(-0.0) ¶                // → -0     (the sign of zero is kept)
```

The asymmetry with `Int` is deliberate. An integer that leaves its range has
nowhere to go but a wrong answer, so it stops; a float that leaves its range
lands on a value IEEE-754 defines, so it continues. Division and modulo by zero
remain errors (`##Div`) for both.

*`==` is exact.* Two floats are equal when they are the same value, with no
tolerance — a tolerance would make equality non-transitive, and no fixed one is
right at both 1e-20 and 1e300. Name the tolerance when you want one:

```zymbol
>>(0.1 + 0.2 == 0.3) ¶            // → #0   (correct: they really differ)
>>(0.1 + 0.2 - 0.3) ¶             // → 0.00000000000000005551115123125783
```

Comparing with a tolerance is a thing you write, not a thing `==` guesses:

```zymbol
<# std/math => m
a = 0.1 + 0.2
b = 0.3
? m::abs(a - b) < 0.000001 {
    >> "close enough" ¶           // → close enough
}
```

Int/Float promotion is unaffected — `1.0 == 1` is true, because the two sides
are promoted and *then* compared exactly.

*`NaN` compares false in every direction*, including against itself. It is the
one value where `x == x` is false, and the reason `<` and `>=` are not each
other's negation:

```zymbol
<# std/math => m
n = m::sqrt(-1.0)
>>(n == n) ¶   // → #0
>>(n <> n) ¶   // → #1
>>(n < 1.0) ¶  // → #0
>>(n >= 1.0) ¶ // → #0   ← not the negation of the line above
```

*Floats print as digits, never as an exponent.* `1.0e21` prints
`1000000000000000000000` and `1.5e-10` prints `0.00000000015`. Scientific
notation is something you ask for, with `#^`:

```zymbol
>> #^|1234567.0| ¶      // → 1.234567e6
>> #^.2|1234567.0| ¶    // → 1.23e6
```

When a quantity may exceed the integer range — a hash, an accumulator over a long
loop — reduce it as you go (`h = h % 1000000`) or hold it as a `Float` and accept
the precision that implies.

### Non-value Types

These constructs exist in Zymbol but are **not first-class values** — they cannot be stored in variables, inspected with `#?`, or passed as arguments.

| Construct | Usage | Why not a value |
|-----------|-------|-----------------|
| Range (`1..5`) | Loop iterator only: `@ i:1..5 { }` | Storing a range raises a runtime error |
| Module (`<# ./m => m`) | Namespace only: `m::fn()`, `m.CONST` | Module alias is not a runtime value |

### Type Inspection with `#?`

The `#?` postfix operator returns a 3-tuple: `(type_symbol, count, display)`.

| Type | `#?` result | `count` meaning |
|------|------------|-----------------|
| Int | `(###, N, val)` | characters of the display, sign included: `-3` → 2 |
| Float | `(##., N, val)` | characters of the display, sign and point included: `-2.5` → 4 |
| String | `(##", N, val)` | character length |
| Char | `(##', 1, val)` | always 1 |
| Bool | `(##?, 1, val)` | always 1 |
| Array | `(##], N, val)` | element count — every element the same type |
| List | `(##[, N, val)` | element count — the elements are **not** all one type |
| Tuple | `(##), N, val)` | element count |
| Dictionary | `(##(, N, val)` | key count |
| Function | `(##(), N, <funct/N>)` | arity |
| Lambda | `(##->, N, <lambd/N>)` | arity |
| Error | `(##Kind, N, ##Kind(msg))` | message length |
| Unit | `(##_, 0, )` | always 0 |

```zymbol
x = 42
>> x#? ¶               // → (###, 2, 42)

f(a, b) { <~ a + b }
fn_ref = f
>> fn_ref#? ¶          // → (##(), 2, <funct/2>)

lam = (a, b) -> a + b
>> lam#? ¶             // → (##->, 2, <lambd/2>)

// Extract type symbol
meta = x#?
t = meta[1]
>> t ¶                 // → ###
```

Named functions use `##()` — the call-syntax symbol. Lambdas use `##->` — their definition syntax. This distinction is visible in both the type symbol (field 1) and the display string (field 3): `<funct/N>` vs `<lambd/N>`.

> **The operand must exist.** `#?` asks what a value *is*, which is a different
> question from whether a name was ever created, and it is not an exception to
> "defined before use":
>
> ```text
> info = nonexistent#?
> error: undefined variable 'nonexistent'
>   help: variables must be defined before use
> ```
>
> This retired an older pattern in which an uncreated name answered
> `("##_", 0, ())`. To let a branch supply a value, give the name one first and
> let the branch replace it — the default then reads as a line rather than as
> the absence of one. `##_` keeps its other meanings: the generic error type,
> and the Unit a rest pattern leaves when it runs out.

Error values use their **kind** as the type symbol — there is no generic `##error` symbol:

```zymbol
get_err() { !? { <~ [1, 2][99] } :! { <~ _err } }
e = get_err()
>> e#? ¶               // → (##Index, 57, ##Index(array index out of bounds: ...))
t = (e#?)[1]
>> t ¶                 // → ##Index
```

---

## 3. Output and Input

### Output `>>`

`>>` does **not** add a newline automatically. Use `¶` (pilcrow, AltGr+R on Spanish keyboard) or `\\` explicitly.

```zymbol
>> "Hello" ¶                        // explicit newline
>> "a=" a " b=" b ¶                 // multiple items by juxtaposition (Haskell-style)
>> a b c ¶                          // identifiers directly
>> add(2, 3) ¶                       // function call in any position
>> "sum=" add(1, 2) " double=" double(5) ¶   // mixed
>> arr$# ¶                          // postfix operators need no parentheses (since v0.0.7)
>> (arr$#) ¶                        // parentheses are still valid, and group when needed
```

Output uses **juxtaposition** (Haskell-style) — values separated by spaces are printed in sequence. `+` is for numeric addition only; using it with strings is a type error:

```zymbol
>> "Score: " score ¶               // ✅ juxtaposition — canonical form
>> 10 + 5 ¶                        // ✅ numeric addition in output → 15
>> "Score: " + score ¶             // ✗ type error — + is not string concat
```

**Parenthesized expressions** can be used as output items directly:

```zymbol
ok = a == b
>> "Equal: " ok ¶                  // ✅ variable
>> "Equal: " (a == b) ¶            // ✅ parenthesized expression — two separate items
>> "Sum: " (x + y) ¶               // ✅ arithmetic in parens
```

> **Note**: `identifier(args)` is a function call in `>>`. `"literal"(expr)` is two
> separate items — the literal and the parenthesized expression — never a call.
> Literals (strings, numbers, booleans) are not callable.

**What `>>` accepts, and where the line is.** The output operator has a narrower grammar than
the rest of the language: arithmetic and everything below it, but not comparison and not the
logical operators.

```zymbol
>> 2 + 3 * 4 ¶                     // ✅ 14 — full arithmetic precedence
>> -7 % 3 ¶                        // ✅ -1 — a leading unary is a term, not the end
>> -2 ^ 2 ¶                        // ✅ 4  — the unary binds tighter than ^
>> (1 == 1) ¶                      // ✅ #1 — a comparison needs parentheses
```

`>> 1 == 1 ¶` and `>> #1 && #0 ¶` are **parse errors**. The reason is juxtaposition: since
`>> "x=" n " end" ¶` is three arguments, the parser has to decide where each one ends, and
`<` and `>` are the same characters that open `<#` and `<~` and close `>>|`. Parentheses lift
anything over the line, and always work.

> **Trap**: `+` and `-` **join** two arguments; they do not separate them.
> `>> "Score: " -95 ¶` is `"Score: " - 95` — arithmetic on a string, which is an error, not
> two items. Write `>> "Score: " (-95) ¶`.

> **Trap**: a line break does **not** end `>>` — it ends at `¶`, `\\`, `}`, `;`, another `>>`, a
> statement keyword or an assignment, so one output may run over several lines. An **edit** that
> starts the next line is therefore an item of the output: after `>> "a"`, a line `d["z"]$~ 2`
> prints the dictionary the edit would build and leaves `d` as it was. `zymbol check` warns —
> *this line continues the `>>` above* (v0.0.11). End the output with `¶` first.

### Newline

```zymbol
>> "text" ¶       // ¶ pilcrow
>> "text" \\      // \\ also works
>> ¶              // blank line
```

### Input `<<`

```zymbol
<< name                        // read into variable (no prompt)
<< "Enter name: " name         // with prompt string
<< "Hello {name}: " response   // interpolated prompt
<< #|n|                        // numeric: parse to Int/Float, else String
```

#### Typed / validated input

A type marker placed **before** the prompt constrains and converts the value at read
time. The markers reuse the cast symbols, with an optional size in parentheses, and the
target variable comes **last**: `<< <typespec> "prompt" var`. On invalid input the prompt
is shown again (it re-prompts until the value is valid); end-of-input aborts.

```zymbol
<< ##.(5,2) "Decimal: " monto   // Float, ≤5 total digits, ≤2 decimals (e.g. 999.99)
<< ##.      "Float: "   f        // Float, any valid number
<< ###(4)   "Entero: "  n        // Int, ≤4 digits (max 9999)
<< ###      "Entero: "  k        // Int, any size
<< ##"(20)  "Texto: "   s        // String, ≤20 characters
<< ##'      "Char: "    c        // exactly one character → Char
```

| Typespec | Reads | Validates | Type |
|---|---|---|---|
| `##.` | free float | parses as a number | `Float` |
| `##.(T,D)` | decimal | ≤T digits total, ≤D decimals, no exponent | `Float` |
| `###` / `###(N)` | integer | integer; `(N)` caps digit count | `Int` |
| `##"` / `##"(N)` | text | `(N)` caps character count | `String` |
| `##'` | one character | length must be exactly 1 | `Char` |

Both engines (tree-walker and `--vm`) validate identically. A leading sign is allowed for
`###`/`##.` and does not count toward the digit budget.

### CLI Arguments

```zymbol
>< args                        // capture CLI args as string array
>> args ¶
// Run: zymbol run script.zy one two three
// → [one, two, three]
```

`><` works in all three engines (tree-walker, `--vm` and the browser engine).

**Where `zymbol run`'s own options stop.** The options of `run` itself — `--vm`,
`--tw`, `--script`, `--keep-temp`, `--keys`, `--count`, `--deny`, `--timeout` and
`-h`/`--help` — are recognised after the
file name until the first argument that is not one of them; from there on,
everything goes to the program. A bare `--` ends them explicitly:

```bash
zymbol run app.zy --help          # zymbol's help: the program never runs
zymbol run app.zy -- --help       # the program gets ["--help"]
zymbol run app.zy --vm -- --vm    # runs under the VM, the program gets ["--vm"]
zymbol run app.zy --version       # the program gets ["--version"]: not an option of run
zymbol run app.zyp -- --help      # the same for a package
```

So a program that answers `--help` — which is every program with a command
line — is documented with `--` in front of it, or reached through a wrapper that
adds it. Found by GoL (GAP-GOL-005).

### Exit Status — `<~` at the top level

A `<~` written outside any function ends the program, and its value is the exit
status the shell sees. It is the same return arrow: `<~` hands a value back to
whoever called, and a program is called by the operating system.

```zymbol
>< args
? args$# < 1 {
    >> "falta el nombre de la cuenta" ¶
    <~ 2                       // wrong usage
}
>> "trabajando" ¶
// falling off the end is exit 0
```

```bash
zymbol run cuenta.zy && echo "ok"     # the `&&` now means something
```

- **The value must be a whole number.** `zymbol check` refuses anything else —
  the exit status is a number to the operating system, and the branch that exits
  is usually the branch that runs least, so a run-time error there would surface
  on the day something had already gone wrong.
- **`<~` with no value** at the top level exits 0.
- **Falling off the end** exits 0, unchanged.
- Inside a function, `<~` returns to the caller as it always has. Only the top
  level reaches the operating system.

> Before v0.0.9 this was a divergence nobody had reported, because nobody writes
> `<~` in a file body: the register VM and the browser engine stopped the
> program and dropped the value, and the tree-walker ignored it and ran the rest
> of the file. Every suite in this project decides by comparing output, and a
> project that only tests by golden never misses an exit code.

---

## 3b. TUI Primitives

Terminal control operators for building interactive terminal UIs.
Both engines run every primitive below, and run it the same way: the `tui` suite of
`zyquality/` drives them through a real terminal and holds the two to one output.

> Most TUI primitives require an enclosing `>>| { }` block (raw mode + alternate screen).
> `>>!` and `>>?` work standalone. `<<|` and `<<|?` require raw mode provided by `>>|`.

### Sleep — `@~`

```zymbol
@~ 500        // pause execution for 500 milliseconds
@~ 1000       // 1 second
@~ 0          // no pause at all: inside >>| it shows what was drawn (see Frames, below)
```

### Clear Screen — `>>!`

```zymbol
>>!           // clear the terminal and move cursor to home (row 1, col 1)
```

### Query Terminal Size — `>>?`

Returns a `(rows, cols)` **positional tuple** with the current terminal dimensions.
Receive it with a tuple pattern — since v0.0.9 the bracket shape is checked, so
`[H, W] = >>?` is a runtime error (REFERENCE.md L32):

```zymbol
(H, W) = >>?
>> "Terminal: " H "x" W ¶     // e.g. Terminal: 40x120
```

With no terminal attached — output redirected to a file, running inside a
container, running in CI — there is nothing to measure, and `>>?` returns the
conventional `(24, 80)` instead of failing. A program that lays itself out with
`>>?` therefore stays runnable when piped; it just lays itself out for 80
columns. Both engines behave identically here.

### Positioned Output — `>>~`

Print at a specific terminal position. Cursor is moved but not restored after printing.

```zymbol
// Full form: (row, col, BKS, fg, bg) where BKS = Bold(1)+Italic(2)+Underline(4)
>>~ (5, 10, 0, 255, 0) > "hello"       // row 5, col 10, default style, fg=255 bg=0

// Position only — no style change
>>~ (3, 1) > "header"

// Sparse form — omit any slot with a comma
>>~ (,,, 196) > "red text"             // fg=196, no cursor move
>>~ (,, 1) > "bold"                    // bold, no cursor move
```

The cursor moves only when both the row and the column are given. With one of them alone,
`>>~ (1,, 1) > "bold"`, it stays where it was.

Variable-based position (tuple variable):

```zymbol
pos = (10, 5)
>>~ pos > "at pos"
```

ANSI color indices (0–255): standard 16 system colors, then 6×6×6 cube (16–231),
then grayscale (232–255). A slot left empty is the terminal's own color; `0` is black.

| | red | green | yellow | blue | magenta | cyan | white |
|---|---|---|---|---|---|---|---|
| normal | 1 | 2 | 3 | 4 | 5 | 6 | 7 |
| bright | 9 | 10 | 11 | 12 | 13 | 14 | 15 |

Black is `0` and gray is `8`. Of the cube, `16 + 36 * r + 6 * g + b`, each from 0 to 5: orange is
`16 + 36 * 5 + 6 * 2`, 208. The first sixteen are the user's: each terminal paints them with
its own theme; the cube and the grays are the same everywhere.

There is no module of color names (D-25 of v0.0.13). A program names them for what they are for, in
its own language, and a change of palette is a change in one place:

```zymbol
BORDE  := 8
COMIDA := 11
```

### The cursor — `>>~ (row, col)` with nothing to print

`>>|` hides the terminal's cursor, which is what a game wants. A program that
edits text wants it shown where the next character will go. `>>~` with a place
and no `> items` does that: nothing is printed, and the terminal's cursor is
shown there. `>>~ (0, 0)` hides it again.

```zymbol
>>| {
    >>!
    >>~ (1, 1) > "hello"
    >>~ (1, 6)                     // the cursor, after "hello"
    <<| k
    >>~ (2, 1) > "status"          // drawing elsewhere does not move it
    <<| k
    >>~ (0, 0)                     // hidden
    <<| k
}
```

It stays where it was put until the program moves or hides it. Every frame shown
in between ends with the cursor back at that place, whatever the frame drew,
and clearing the screen with `>>!` does not hide it. Each `>>|` begins with the
cursor hidden. It is the terminal's own cursor, so it blinks and has the shape
and colour the user chose, and a screen reader follows it.

- The place counts rows and columns from 1, like any other `>>~`. A place
  outside that numbering, other than `(0, 0)`, is a `##Range`. A slot that is
  not an Int is a `##Type`.
- The place can be held in a variable: `at = (r, c)` then `>>~ at`. It must be a
  tuple of two Ints.
- Only a place is accepted. `>>~ (1, 6, 1)` with nothing to print is a syntax
  error, because a style has nothing to apply to. The empty slot of `>>~ (1,)`
  is refused too: a cursor is never left half where it was.
- Outside `>>|` the cursor belongs to the shell, so `>>~ (row, col)` there is an
  error.

> Since v0.0.12 (D-16). Before that, a program that wanted a cursor drew its own,
> one cell in inverted colours (DIS-ZYE-004 in `ZyEdit/HALLAZGOS.md`).

### Key Input

`<<|` reads one keypress (blocking). `<<|?` polls without blocking.

```zymbol
// Blocking — waits until a key is pressed
<<| k
>> "key: " k ¶

// Non-blocking — '\0' if no key is pending
<<|? k
? k <> '\0' { >> "pressed: " k ¶ }
```

Special keys are mapped to single-character symbols:

| Key | Value |
|-----|-------|
| Arrow Up | `'↑'` (U+2191) |
| Arrow Down | `'↓'` (U+2193) |
| Arrow Left | `'←'` (U+2190) |
| Arrow Right | `'→'` (U+2192) |
| Home | `'⇱'` (U+21F1) |
| End | `'⇲'` (U+21F2) |
| Page Up | `'⇞'` (U+21DE) |
| Page Down | `'⇟'` (U+21DF) |
| Delete | `'⌦'` (U+2326) |
| Shift+Tab | `'⇤'` (U+21E4) |
| F1 … F12 | `'①'` … `'⑫'` (U+2460 … U+246B) |
| Enter | `'\n'` — a line feed, even though the keyboard sends a carriage return |
| Escape | `0d27` |
| Tab | `0d9` |
| Backspace | `0d127` (DEL) — what the terminal sends for that key |
| Ctrl + *letter* | its control character: Ctrl+A is `0d1`, Ctrl+S is `0d19` |
| Any other key with no name (Insert, media keys) | `'\0'` |
| The window changed size (not a key) | `'⤢'` (U+2922), with `m = 0` — see below |
| Other | the character as-is |

> The keys that are not text come back as glyphs, not as letters. Match them
> directly, as in `? k == '↑' { }` or `? k == '⇱' { }`. Every letter stays free
> for commands, uppercase included.

**Which modifiers were held: `<<| k, m`.** A second variable receives them as
an Int: Shift = 1, Alt = 2, Ctrl = 4, added together. `<<|? k, m` does the same,
and with no key pending it gives `'\0'` and `0`. `<<| k` alone is unchanged.

```zymbol
>>| {
    <<| k, m
    ? k == '→' && m == 1 { >> "Shift+→: extend the selection" ¶ }
    _? k == '→' && m == 4 { >> "Ctrl+→: next word" ¶ }
    _? k == '→' { >> "→: next character" ¶ }
}
```

Shift is reported only for keys that are not text. A capital `'A'` arrives with
`m = 0`, because the character already says Shift was held, and Caps Lock gives
the same `'A'`. The same goes for `'!'` and every other character Shift
produces. Shift+Tab is `'⇤'` with `m = 1`. AltGr reaches a program as Ctrl+Alt,
so a character typed with it (`'@'` on a Spanish keyboard) also arrives with
`m = 0`.

> Since v0.0.12. Before that, Home, End, Page Up, Page Down, Delete and the
> function keys all arrived as `'\0'`, the same value `<<|?` gives when no key
> was pressed, and no modifier could be read at all (DIS-ZYE-001..003 in
> `ZyEdit/HALLAZGOS.md`; decisions D-13, D-14 and D-15).

**The window changed size: `'⤢'`.** A program waiting on `<<|` or polling with
`<<|?` receives `'⤢'` when the terminal's window, or the playground's panel,
changes size. It is not a key: it is the program's cue to ask `>>?` again and
redraw. Before it was read, the screen has already taken the new size: what was
drawn keeps its place, and what no longer fits is cut.

```zymbol
>>| {
    @ {
        (h, w) = >>?
        dibujar(h, w)
        <<| k, m
        ? k == '⤢' { @> }              // redraw at the new size
        ? k == 'q' { @! }
    }
}
```

A program that does not look for `'⤢'` treats it as any key it does not know:
a "press any key" screen also goes on when the window is resized.

> Since v0.0.12 (D-17). Before that a program blocked in `<<|` learned nothing
> until the next key, so an editor had to poll `<<|?` and compare `>>?` every few
> milliseconds (GAP-ZYE-012 in `ZyEdit/HALLAZGOS.md`).

**Control keys are still their control characters.** What the terminal sends
for Ctrl+A *is* the byte 1, and `0d1` writes it. So `<<| k` is enough for a
shortcut, and `m` adds `4` to it when the program asks for `m`. A shortcut is an
ordinary comparison, and "is this a control key" is arithmetic on the code
point:

```zymbol
<<| k
? k == 0d19 { guardar() }              // Ctrl+S
? k == 0d17 { salir() }                // Ctrl+Q
es_control(t) { <~ (#|t| < 32) || (#|t| == 127) }
```

> Until v0.0.9 this was not so: Ctrl+A arrived as the letter `a`, so no program
> could offer a Ctrl shortcut — the shortcut fired when the user typed that
> letter into a text field — and Tab and Backspace both arrived as `0d0`, one
> value for two keys, which made a form where Tab moves between fields
> impossible to write: every jump would have erased a character.

A field that accepts "any printable character" should say so, and skip the rest:

```zymbol
_? es_control(t) { }                    // not typed into the field
_ { texto = texto "" t }
```

### TUI Block — `>>|`

Enters a full-screen TUI context: alternate screen + raw mode. Cleans up on exit.

```zymbol
>>| {
    >>!                            // clear alternate screen
    >>~ (1, 1) > "Press q to quit"
    @ {                            // game loop
        <<| k
        ? k == 'q' { @! }
        // render frame
    }
}
// terminal restored to normal after the block
```

> `>>|` errors if the process is not attached to a TTY (e.g. redirected output).
> Use it only for interactive programs.

### Frames — when the screen shows what was drawn

Inside `>>|`, what a program draws (`>>`, `¶`, `>>!`, `>>~`) does not reach the screen as it
is written. It is kept in a **frame**, and the frame is shown when the program waits:

| The program | The frame is shown |
|---|---|
| `<<\|` or `<<\|?` | before the key is read |
| `<<` | before the line is read |
| `@~ n`, `@~ 0` included | before the pause |
| leaves `>>\|` | however it leaves: at the end, by `@!` or by an error |

So a whole screen appears at once, never half drawn. That includes a redraw that starts with
`>>!`, which would otherwise flash the cleared screen first. A terminal that understands
synchronized update (kitty, WezTerm, foot, iTerm2, Windows Terminal) paints the frame in one go.
Any other terminal still receives it in a single write.

**Show it now: `@~ 0`.** A program that draws and then computes without waiting, such as a
game engine choosing its move, would show its screen only once the computing is over.
`@~ 0` is a wait of no time, so it shows the frame:

```zymbol
>>| {
    >>~ (1, 1) > "thinking…"
    @~ 0                         // show it now: the search below waits for nothing
    move = search(board)
    >>~ (2, 1) > "played " move
    <<| k
}
```

A game loop needs nothing extra, because it waits on every turn (`<<|?` or `@~`). A frame that
grows past 1 MiB without the program waiting is shown anyway. That limit guards memory and is
not something a program should rely on.

> Since v0.0.12. Before that, each `>>~` reached the terminal as a write of its own, so a
> redraw could be seen while it was being drawn (GAP-ZYE-015 in `ZyEdit/HALLAZGOS.md`).

### Testing a full-screen program — `zymbol run --keys`

A full-screen program can be run with no terminal at all, from a script of keys:

```bash
zymbol run app.zy --keys app.keys
```

`>>|` then draws on a virtual screen of 24 rows by 80 columns (until a `RESIZE`
step changes it) instead of taking over the terminal, `>>?` answers `(24, 80)`, `<<|` and `<<|?` read the keys from
the file, `@~` does not wait, and when the block ends its **last frame** is
written to the output as plain text — styles and colours dropped, columns as a
terminal lays them out. So the screen can be held in a golden, and a test can
say what a person would have seen.

The key file has one step per line (blank lines and `#` comments are ignored):

| line | what the program receives |
|---|---|
| a single character | that character |
| `SPACE` `ENTER` `ESC` `TAB` `BACKSPACE` | `' '`, `'\n'`, 27, `'\t'`, 127 — as a real keyboard gives them |
| `UP` `DOWN` `LEFT` `RIGHT` | `↑` `↓` `←` `→` |
| `HOME` `END` `PGUP` `PGDN` `DEL` `BACKTAB` | `⇱` `⇲` `⇞` `⇟` `⌦` `⇤` |
| `F1` … `F12` | `①` … `⑫` |
| `CTRL+S` | the control character, 19, with `m = 4` |
| `SHIFT+RIGHT`, `ALT+x`, `CTRL+ALT+DEL` | the key with those modifiers in `m`. The prefixes go in any order, before any key |
| `WAIT 10` | the next ten `<<|?` find no key — a running loop advances by polls, not by a clock |
| `SHOW` | the current frame is written to the output — a menu the last frame no longer shows |
| `RESIZE 10 30` | the window becomes 10 rows by 30 columns: the screen takes that size, `>>?` answers it, and `<<|` receives `'⤢'` |

A frame with the cursor shown (`>>~ (row, col)`, above) ends with one more line
that says where: `[cursor 1,6]`. A frame with the cursor hidden has no such
line, which is every frame a program drew before v0.0.12.

The names and prefixes give what a real keyboard gives, through the same rule:
`SHIFT+A` and `A` are both `'A'` with `m = 0`, and `BACKTAB` and `SHIFT+TAB` are
both `'⇤'` with `m = 1`.

A blocking `<<|` with no key left is an error (`--keys: the key script ran out
while the program waited for a key`): in a test, a program waiting for a key
nobody wrote has failed, not stalled. Without `--keys`, `>>|` with no terminal
still fails — the virtual screen is asked for, never guessed.

---

## 4. Variables and Constants

```zymbol
x = 10              // mutable variable
PI := 3.14159       // constant (immutable — reassignment is a runtime error)
name = "Alice"
active = #1

// Explicit destruction
\ x                 // releases x from current scope
```

### Constant Scope

Constants follow the same lexical rules as variables, with one deliberate
exception — **top-level constants are global**:

- A `:=` declared at the top level of a script is visible **everywhere** in
  that script: inside any function at any call depth, through recursion and
  lambda frames (v0.0.8 — previously the tree-walker lost them at call
  depth ≥ 2). It stays immutable everywhere.
- A `:=` declared inside a block dies when the block ends, like a variable.
- Redeclaring a constant visible in the current scope is an error.
- Module code never sees the importing script's constants — modules only see
  their own state (see section 17).

### Compound Assignment Operators

```zymbol
x = 10
x += 5    // x = 15
x -= 3    // x = 12
x *= 2    // x = 24
x /= 3    // x = 8
x %= 3    // x = 2
x ^= 2    // x = 4  (x = x ^ 2)
x++       // x = 5  (equivalent to x += 1)
x--       // x = 4  (equivalent to x -= 1)
```

### Variable Scope

Regular variables follow **lexical scoping**: a variable declared in an outer block is
visible and writable from any inner block. A variable declared inside a block is
destroyed automatically when that block ends — it is not visible outside.

```zymbol
x = 10

? x > 0 {
    y = x * 2    // x is visible here (outer → inner: allowed)
    >> y ¶       // → 20
}

// y no longer exists here — destroyed when the block ended
// x is still alive
>> x ¶           // → 10
```

This applies to `? {}`, `_? {}`, `_ {}`, `@ {}`, and any other block construct.

```zymbol
total = 0
@ i:1..5 {
    partial = i * 10    // partial lives only for this iteration
    total = total + i   // total is outer — writable from here
}
>> total ¶   // → 15
// partial no longer exists
```

### Underscore Variables (`_name`)

A variable whose name begins with `_` has **exact block scope**: it exists only within
the block where it is declared. It is not visible from inner blocks, outer blocks, or
sibling blocks.

```zymbol
// Valid — _temp used only in its own block
? #1 {
    _temp = expensive_call()
    >> _temp ¶
}   // _temp destroyed here

// Valid — independent _temp in a sibling block
? #1 {
    _temp = other_call()
    >> _temp ¶
}
```

```zymbol
// ERROR — _outer declared in outer block, accessed from inner block
? #1 {
    _outer = 42
    ? #1 {
        >> _outer ¶   // semantic error: cannot access underscore variable from inner scope
    }
}
```

```zymbol
// ERROR — _counter declared in outer scope, modified from loop body
_counter = 0
@ i:1..5 {
    _counter = _counter + 1   // semantic error: cannot access underscore variable from inner scope
}
```

Use a regular variable when you need to read or mutate a value across scope boundaries:

```zymbol
// Correct pattern: pre-declare as a regular variable
cmd  = ""
args = ""
? has_space {
    cmd  = input$[1..p-1]
    args = input$[p+1..-1]
}
// cmd and args are still alive here
```

The `_` prefix is intended for short-lived temporaries that must not leak outside their
block. The compiler enforces this at the semantic analysis phase.

A function's body is not a block inside the file: it is a space of its own, and may use a
`_name` that the file uses too ([§9](#function-scope)). A module's `_name` is out of reach of the
module's functions, for reading and for writing; its state takes a plain name.

### Explicit Lifetime End

`\ var` destroys a variable before its block ends:

```zymbol
? #1 {
    _resource = load_data()
    process(_resource)
    \ _resource           // released here, before block exit
    do_other_work()       // _resource no longer exists
}
```

This works for both regular and `_`-prefixed variables.

### Variable Lifecycle

The complete life of a variable, as implemented in both engines (v0.0.8):

| Phase | When | Mechanism |
|-------|------|-----------|
| Birth | First assignment (`=`, destructuring, `<<`, `<<\|`, `><`) | Created in the innermost scope; if the name is visible in an outer scope, that variable is updated instead (no shadowing) |
| Block death | Enclosing block ends | Scope popped; block-local variables released |
| Frame death | Function returns | The whole call frame is released |
| **Auto-free** | **Right after the statement containing its last use** | Last-use analysis releases the value early — see below |
| Explicit death | `\ var` | Immediate destruction; reassignment resurrects the name, where `\` took it from |
| Program end | Last statement | Everything remaining is released |

**Automatic destruction at last use (auto-free)** — since v0.0.8, both engines
release a variable's memory right after the last statement that mentions it,
instead of waiting for its scope to end. This is an **invisible optimization**:
it never changes what a correct program prints or returns — it only lowers peak
memory (e.g. a large array processed early in a long script is reclaimed
immediately after its last use).

The analysis is deliberately conservative. A variable is **never** auto-freed
when it is: a constant (`:=`), hot (`x°`/`°x`), `_`-prefixed, a module-level
binding, an output/mutable parameter (`<~`/`~`), or a free variable of a named
function that is used as a first-class value. Mentions inside string
interpolations (`"{var}"`), lambda bodies, nested blocks, and loop bodies all
count as uses. When in doubt, the variable simply lives until its scope ends,
as before.

> `\ var` remains the only *observable* destruction: using a variable after
> `\` is a lifetime error. Auto-free never produces that error in a correct
> program — if you ever see `internal: use after auto-destruction`, it is an
> interpreter bug: please report it.

**A read that `\` has certainly destroyed is warned before it runs** (v0.0.11). Where
every path to a read goes through `\ x` with no new assignment of `x` in between,
`zymbol check` — and `run`, before running, in both engines and in the editor — says so:

```text
warning: 'x' is read after '\ x' destroyed it (line 2)
  = help: this read fails when it runs — move the destruction after it, or remove it
```

It is a warning and not an error: the read is still a run-time error when it runs, and
`!?` still catches it, so a read in a branch that never runs costs nothing (`MEM-8`).

**Reassigning a destroyed name** gives it back to the scope `\` took it from,
from whichever block the assignment is in — a `?`, a loop's body, a loop's own
variable, a destructuring (v0.0.11). A block that does not run, or a loop that
turns zero times, gives nothing back; a lambda or a function writes only its own
names, so it gives back nothing of the file's.

```zymbol
x = 5
\ x
@ i:1..3 { x = i * 10 }
>> x ¶           // → 30
```

> **A module's variable** follows the same rule, and it is the module's that
> ends: after `\ c` in one function of a module, every function of that module
> finds `c` destroyed, and assigning `c` — from any of them — gives it back to
> the module. A function that reads state another one may destroy says what it
> does about it: `mostrar() { !? { <~ c } :! { <~ "no hay c" } }` (v0.0.10).

### A Statement That Only Reads

A statement that is nothing but a name reads the variable and throws the value
away. Since v0.0.9 the analyser says so, rather than letting it pass as if it
had done something:

```text
x = 5
x                 warning: this statement does nothing: 'x' is read and discarded
                  = help: remove it, or use it — `>> name ¶` to print it

arr$#             warning: this statement does nothing: `$#` builds a value and
                  it is discarded
                  = help: remove it, or use the result — assign it, print it,
                          or pass it on
```

The second one follows from the rule of the result: a `$` whose result is used
**builds**, and one whose result is discarded **modifies** (COLLECTIONS.md).
`$#` has nothing to modify, so discarding its result leaves the statement with
no effect at all. An operation that does modify — `arr$+ 5` — is a statement in
its own right and warns about nothing.

### String Interpolation

Works in **any context** — assignments, arguments, array literals, etc.:

```zymbol
greet(s) { <~ s }

name = "World"
msg = "Hello {name}!"           // in assignment
greet("Hello {name}")           // as argument
arr = ["item {name}", "x"]      // in array literal
x = 42
combined = "val={x}, name={name}"
>> combined ¶                   // → val=42, name=World
```

To include a **literal `{` or `}`** in a string (without triggering interpolation), escape with a backslash:

```zymbol
>> "Use \{ and \} as literal braces" ¶   // → Use { and } as literal braces
json = "\{\"key\":\"value\"\}"
>> json ¶                                // → {"key":"value"}
```

**The escape is symmetric**: a brace that is neither escaped nor part of an
interpolation is an error, on either side.

```text
"\{\"n\":1}"     error: unmatched '}' in string
                  help: the escape is symmetric — write \} for a literal
                        brace, as \{ is for the opening one
"}"               the same error
"{{…}}"           error: invalid character in string interpolation
                  help: interpolation must be {identifier} — use \{ for a
                        literal brace
```

Doubling the brace is how Rust and Python spell a literal one; Zymbol does not
borrow that — `\{` and `\}` are the spelling, and only those.

> A name used **only** inside an interpolated string counts as used: the analyzer reads
> interpolations, so `name = "World"` followed by `"Hello {name}!"` warns about nothing.
> (Earlier versions emitted a false `unused variable` here — REFERENCE.md L9.)

### Hot Definition Operator `°` (U+00B0)

Two forms control where the auto-initialized variable lives:

| Form | Position | Anchors to |
|------|----------|-----------|
| Postfix `x°` | LHS or RHS | Nearest enclosing `@` scope — dies when the loop ends |
| Prefix `°x` | LHS or RHS | Scope **above** the nearest `@` — survives the loop |

Both forms auto-initialize to the **neutral value** on the very first use.

**Prefix `°x` on RHS** — the cleanest form for loop accumulators:

```zymbol
// °total in RHS: auto-init above @ on first use, survives loop
@ item:[10, 20, 30] {
    total = °total + item    // first use: total = 0 + 10 = 10
}
>> total ¶                   // → 60

// °arr in RHS: auto-init to [] above @, survives loop
@ x:[1, 2, 3] {
    arr = °arr$+ x           // first use: arr = []$+ x = [x]
}
>> arr ¶                     // → [1, 2, 3]

// °x on LHS: equivalent for compound operators
@ item:[10, 20, 30] {
    °sum += item             // same semantics as sum = °sum + item
}
>> sum ¶                     // → 60

// x° (postfix): lives only while the loop runs
@ i:[1, 2, 3] {
    i° += 1                  // visible inside the loop only
}
// i is NOT accessible here — it died with the loop scope
```

**String accumulation** — use `°x` on LHS with plain RHS:

```zymbol
@ ch:["a", "b", "c"] {
    °resultado = resultado ch    // neutral "" on first use; survives loop
}
>> resultado ¶                   // → abc
```

**Prefix `°x` in nested scopes:**

```zymbol
// °pares inside ? inside @ — anchors above the @, survives to global
@ i:[1, 2, 3, 4, 5] {
    ? i % 2 == 0 {
        °pares += i
    }
}
>> pares ¶               // → 6

// °acum_k inside nested @ k — anchors to outer @ j scope
@ _j:[1, 2] {
    @ k:[10, 20] {
        °acum_k += k
    }
    >> acum_k ¶          // → 30  (after _j=1)
                         // → 60  (after _j=2, persists across iterations)
}
```

**Outside any loop**, both `x°` and `°x` anchor to the global/function scope:

```zymbol
x° *= 7    // outside any loop → global scope → x = 7
>> x ¶     // → 7
```

**Neutral values by context:**

| Operation | Neutral |
|-----------|---------|
| `+=` `-=` | `0` (Int) or `0.0` (Float) |
| `*=` `/=` `/!=` | `1` |
| `$+` (array append) | `[]` |
| juxtaposition (string) | `""` |

**Semantic warnings** — emitted but not errors:
- `x° ^= 2` — hot-def power: always `0` on first use

> Both `x°` and `°x` work in **both engines** (tree-walker and `--vm`).
> Inside a function that contains no `@` loop of its own, they anchor to the
> function's scope — the variable dies when the function returns, even when the
> function is called from inside a caller's loop (fixed in v0.0.8; previously
> this panicked the tree-walker).

---

## 5. Operators

### Arithmetic

```zymbol
a = 10
b = 3
>> a + b ¶   // 13
>> a - b ¶   // 7
>> a * b ¶   // 30
>> a / b ¶   // 3.3333333333333335  (always a Float)
>> a /! b ¶  // 3  (integer division: two Ints, cut toward zero)
>> a % b ¶   // 1  (modulo: what `/!` leaves over)
>> a ^ b ¶   // 1000 (exponentiation)
>> -a ¶      // -10 (unary negation)
>> +a ¶      // 10  (unary plus: a number as it is)
```

**`/` always gives a Float, `/!` always gives an Int** (v0.0.13). `6 / 2` is a Float that
prints `3`; `6 /! 2` is the Int `3`. An index, a range, a slice, a count and `$*` take Ints, so
the middle of a list is `/!`:

```zymbol
v = [10, 20, 30, 40]
>> v[v$# /! 2] ¶          // → 20
>> (6 / 2)#? ¶            // → (##., 1, 3)
>> (6 /! 2)#? ¶           // → (###, 1, 3)
>> (-7 /! 2) " " (-7 % 2) ¶   // → -3 -1
```

`v[v$# / 2]` is refused before the program runs, and the message names `/!`. `/!` takes two
Ints and nothing else: `7.5 /! 2` is a `##Type`, and `##!7.5 /! 2` is how a program says it
wants the decimals gone first. Both raise `##Div` on zero. Their compounds are `/=` and `/!=`.

> **Before v0.0.13** `/` between two Ints was the integer division. A program written for it
> puts `/!` where it needs an Int.

Unary `+` and `-` take a number and nothing else: `+"a"` and `-"a"` are errors, not
conversions.

A unary (`-`, `+`, `!`) applies to its operand **together with** what follows the operand —
an index, a key, a `$` operation or a call:

```zymbol
v = [4, 5]
d = #(precio: 10)
vistos = [3, 7]
>> -v[1] ¶            // → -4
>> -d.precio ¶        // → -10
>> -v$# ¶             // → -2
>> !vistos$? 5 ¶      // → #1
```

So `!vistos$? 5` needs no parentheses, and `(-v)[1]` is the form that negates first — an
error on an array. `^` is not one of these: `-2 ^ 2` is `(-2) ^ 2`, 4.

### Comparison

```zymbol
a == b    // equal
a <> b    // not equal
a < b     // less than
a <= b    // less than or equal
a > b     // greater than
a >= b    // greater than or equal
```

**Ordering (`<`, `<=`, `>`, `>=`) follows one rule:**

- **Numeric** when *both* sides are numbers. A string counts as a number when
  `#|…|` would convert it — digits from **any** of the 69 supported scripts:

  ```zymbol
  >> ("10" > "9") ¶      // #1 — 10 > 9, not codepoint order
  >> ("१०" > "९") ¶      // #1 — same comparison, Devanagari digits
  >> ("४२" > 5) ¶        // #1
  >> ("५" > "४") ¶       // #1
  ```

  No script is privileged: whatever ASCII digits do, every other script does.
- **By code point** when two texts are not both numbers (`"abc" < "abd"` → `#1`,
  `"Z" < "a"` → `#1`, `"10" < "1a"` → `#1`). Not by language: `Ё` (U+0401) goes
  before `А` (U+0410), in every engine and on every machine.
- **An error** when a number meets text that is not a number
  (`"abc" > 5` → *cannot compare string 'abc' with integer 5*), and its kind
  is `##Parse`: reading the text as a number is what failed.

Chars compare by code point and Bools order `#0 < #1`.

Mixed, the two readings of a text are not a total order: `"2" < "10"` (numbers),
`"10" < "1a"` and `"1a" < "2"` (code points) is a cycle. That is why `$^+` and
`$^-` do not sort by this rule — see [Sort](#sort).

Equality is *not* part of this rule: `==` never coerces, so `"5" == 5` is `#0`
in every engine, and so is `"५" == 5`.

### The Unit Value

**`##_` is the Unit literal** (v0.0.9), and it is how you ask whether something
is absent. Unit was the only type in the language whose value could not be
written: reachable everywhere — a function without `<~`, `json::decode("null")`,
a `NULL` column out of `std/db` — and unspellable, so asking meant taking the
type reflection apart. `##_` is not a new mark: it was already Unit's type
symbol and already the "any kind" mark in `:! ##_`, and both are the reading `_`
has throughout the language — the one that is not specified.

```zymbol
nada() { }
u = nada()
>> (u == ##_) ¶            // → #1
>> (##_ == "") ¶           // → #0
>> "[" ##_ "]" ¶           // → []
```

Do not ask it by the count. `#?`'s second field is 0 for **four** values — Unit,
`""`, `[]` and `#()` — so a predicate written on it answers yes to all four, and
an empty text column is an everyday thing. Compare instead:

```zymbol
es_nulo(v) { <~ v == ##_ }
```

**Collections compare by value; functions compare by identity.** Two arrays,
tuples or dictionaries are equal when they hold the same things — for a
dictionary, the same keys with the same values, in whatever order they were
inserted. A **function** is equal only to *itself*: two names for one function
agree, and two functions with the same body do not, because they are two
functions.

```zymbol
uno(x) { <~ x + 1 }
dos(x) { <~ x + 1 }     // el mismo cuerpo, otra función
a = uno
>> (a == uno) ¶         // → #1
>> (uno == dos) ¶       // → #0

l = (x -> x)
m = l                   // el mismo cierre, otro nombre
>> (l == m) ¶           // → #1
>> (l == (x -> x)) ¶    // → #0
```

A lambda is the *evaluation* that made it, so one written inside a loop is a new
function each time round — each closing over its own values, and each equal to
itself alone.

### Logical

```zymbol
#1 && #0   // #0 (false)
#1 || #0   // #1 (true)
!#1        // #0 (not)
```

Logical operators always return a Bool, and they **only take** Bools. There is no
truthiness in Zymbol: `7 && #1` is a runtime error, not `#1`, and so is
`0 && #1` — a `0` is a number, not a false. The same rule the loop specifier
follows (`@ <expr>` is a count or a condition, never a truthy value), and the
same for the unary operators: `!7` and `-"a"` are refused, not coerced.

```zymbol
>> (7 && 3) ¶      // warning: logical operation on non-boolean type: Int
                   // Runtime error: logical AND requires boolean operands, got Int
>> (!7) ¶          // Runtime error: logical NOT requires boolean operand, got Int
```

`&&` and `||` **short-circuit**: `#0 && f()` does not call `f()`, and the
right-hand operand is not even type-checked when it is not reached.

Under an active numeral mode the result is displayed with the active script
digit:

```zymbol
#०९#
>> (#1 && #0) ¶   // → #०  (false in Devanagari)
>> (#1 || #0) ¶   // → #१  (true  in Devanagari)
>> !(#0) ¶        // → #१
```

### String Concatenation

Two correct forms — use the one that fits the context:

```zymbol
name = "Alice"
n = 42

// 1. Juxtaposition in >> (canonical output form)
>> "Hello " name " you have " n " items" ¶

// 2. Interpolation (most readable for complex strings)
desc = "Hello {name}, you have {n} items"
```

> **Note**: `+` is for **numeric addition only**. `"text" + value` is a type error.
> Use juxtaposition or interpolation for strings.

---

## 6. Control Flow

```zymbol
x = 7

// Simple if
? x > 0 { >> "positive" ¶ }

// if-else
? x > 0 {
    >> "positive" ¶
} _ {
    >> "not positive" ¶
}

// if-elseif-else
? x > 100 {
    >> "large" ¶
} _? x > 0 {
    >> "positive" ¶
} _? x == 0 {
    >> "zero" ¶
} _ {
    >> "negative" ¶
}
```

`{ }` braces are **required** even for single-statement bodies.

### A condition is a Bool

The condition of `?` and of each `_?` is a Bool, and nothing else is read as one.
There is no truthiness in Zymbol: an Int is not true for being different from 0,
a String is not true for having characters, a collection is not true for having
elements. It is the rule the loop specifier, `&&` `||` `!`, a `$|` predicate and a
`$^` comparator already followed.

```zymbol
xs = [1, 2]

? xs$# > 0 { >> "has elements" ¶ }     // → has elements

vacio(v) {
    ? v { <~ "si" }
    <~ "no"
}

>> vacio(#1) ¶                         // → si

!? {
    >> vacio(xs) ¶
} :! ##Type {
    >> "not a Bool" ¶                  // → not a Bool
}
```

Where the type is known the program is refused before it runs — `? xs { … }`
written directly is `error: a condition must be a Bool, got [Int]`. Where it is
not, as through the parameter above, it is a `##Type` error at run time, raised
before either block runs.

> Until v0.0.10 this was a warning and each engine then chose a branch by rules
> of its own: with `xs = [1, 2]` the tree-walker ran the `_` block and the VM and
> the browser engine ran the `?` block, all three exiting 0. Nine of the thirteen
> kinds of value diverged that way.

### Code that cannot run

Three shapes are warned about in every engine, on `run` and on `check`, because they
can be decided without running anything. The program still runs.

```text
f(x) {
    <~ x
    >> "never" ¶      // after '<~' (or '@!', '@>') in the same block
}
g(x) {
    ? x > 0 { <~ 1 } _ { <~ 2 }
    >> "never" ¶      // every branch of the '?' above leaves the block
}
? #0 { >> "never" ¶ }                   // its condition is always #0
? 1 == 2 { >> "never" ¶ }               // literals only: folded
? #1 { >> "a" ¶ } _ { >> "never" ¶ }    // an earlier condition is always #1
@ #0 { >> "never" ¶ }                   // a loop that never runs
```

A condition is folded only when it is made of Bool and number literals, `!`, unary `-`,
`&&`, `||` and the comparisons. Anything that depends on a value — a variable, a call —
is never folded: whether a branch can run for the values a program actually produces is
not something a warning can decide.

`? #1 { … }` with no other branch is **not** warned about: it is how a block with a scope
of its own is written (see *Variable Scope*), and everything in it runs.

---

## 7. Match

`??` is **pure pattern matching** — it does not evaluate boolean conditions (use `?`/`_?` for
conditional branching). Seven pattern types are available: Literal, Range, Comparison, Wildcard,
Ident, List and Error. Any of them can be combined with `||` into alternatives.

### Literal and Range Patterns

```zymbol
score = 85
grade = ?? score {
    90..100 => 'A'
    80..89  => 'B'
    70..79  => 'C'
    60..69  => 'D'
    _       => 'F'
}
>> "grade: " grade ¶

color = "red"
code = ?? color {
    "red"   => "#FF0000"
    "green" => "#00FF00"
    "blue"  => "#0000FF"
    _       => "#000000"
}
>> code ¶
```

### Comparison Patterns

A comparison pattern (`< expr`, `> expr`, `<= expr`, `>= expr`, `== expr`, `<> expr`) implicitly
compares the scrutinee against `expr`. Arms are tested in order; first match wins.

```zymbol
temperature = -5
state = ?? temperature {
    < 0   => "ice"
    < 20  => "cold"
    < 35  => "warm"
    _     => "hot"
}
>> state ¶    // → ice

n = 42
?? n {
    == 0    => { >> "zero" ¶ }
    < 0     => { >> "negative" ¶ }
    _       => { >> "positive: " n ¶ }    // → positive: 42
}
```

### Ident Patterns

An identifier used as a pattern looks up the named variable at runtime:
- **Scalar variable** → equality check (`scrutinee == var`)
- **Array variable** → containment check (`scrutinee ∈ var`)

```zymbol
expected = 200
code = 200
r1 = ?? code {
    expected => "ok"
    _        => "fail"
}
>> r1 ¶    // → ok

weekdays = ["Mon", "Tue", "Wed", "Thu", "Fri"]
day = "Mon"
r2 = ?? day {
    weekdays => "weekday"
    _        => "weekend"
}
>> r2 ¶    // → weekday
```

The pattern **reads** the name, like any other use of it: the name has to exist, and
inside a named function it cannot be a variable of the file — pass it as a parameter.

A named function is a value, so it can be the pattern too, and it is compared by
identity, as `==` compares functions:

```zymbol
double(x) { <~ x * 2 }
triple(x) { <~ x * 3 }

which(f) {
    <~ ?? f {
        double => "doubles"
        triple => "triples"
        _      => "something else"
    }
}

>> which(double) ¶     // → doubles
>> which(triple) ¶     // → triples
>> which(5) ¶          // → something else
```

A module alias is **not** a value: `M =>`, like `x = M` or `M == M`, is refused before
the program runs — `'M' is a module, not a value`. A module is reached through its
members, `M::name(…)` and `M.NAME`.

### List Patterns

`[...]` patterns have **dual semantics** based on the scrutinee's type at runtime:

- **Array scrutinee** → structural match (length + element-by-element)
- **Scalar scrutinee** → containment: does the scalar appear in the literal list?

An element is `_`, a value, a name whose value is compared, a nested list pattern, **a range
or a comparison** — and each means what the same pattern means in an arm (v0.0.11). So
`[1..5, 7]` against a scalar is `1..5 || 7`, and against an array it tests one element each:

```zymbol
>> ?? 4 { [1..2, 4..6] => "in"  _ => "out" } ¶        // → in
>> ?? [3, 9] { [1..5, > 8] => "fits"  _ => "no" } ¶   // → fits
>> ?? [9] { [1..5] => "fits"  _ => "no" } ¶           // → no
```

```zymbol
// Scalar containment
n = 3
label = ?? n {
    [1, 2] => "low"
    [3, 4] => "mid"
    [5, 6] => "high"
    _      => "other"
}
>> label ¶    // → mid

// Structural array match
cmd = ["run", "main.zy"]
?? cmd {
    ["run", _]    => { >> "run command" ¶ }
    ["build", _]  => { >> "build command" ¶ }
    []            => { >> "empty" ¶ }
    _             => { >> "unknown" ¶ }
}
// → run command

// Match on array length/shape
data = [10, 20, 30]
?? data {
    [_]       => { >> "one element" ¶ }
    [_, _]    => { >> "two elements" ¶ }
    [_, _, _] => { >> "three elements" ¶ }
    _         => { >> "more" ¶ }
}
// → three elements
```

### Error Patterns — `##Kind(m)`

The spelling that builds an error takes it apart. `##Kind(m)` matches an error of
that kind and puts its message in `m`; `##Kind(_)` and `##Kind` match the kind alone,
as `:! ##Kind` does.

```zymbol
leer_regla(t) {
    ? t$# == 0 { <~ ##Parse("regla vacía") }
    <~ t
}
describir(r) {
    <~ ?? r {
        ##Parse(msg) => ("no se pudo leer: " msg)
        ##IO         => "sin archivo"
        _            => ("regla: " r)
    }
}
>> describir(leer_regla("")) ¶      // → no se pudo leer: regla vacía
>> describir(leer_regla("B3")) ¶    // → regla: B3
```

- **It is the only pattern that creates a name**, and the name is born the way
  `m = …` is born: a `m` already visible is assigned, a new one lives in the arm.
- **It stands alone in its arm.** `##A(m) || ##B(m)` is refused — `m` would not
  exist when the other alternative matched — and so is an error pattern inside a
  list pattern. `##A(_) || ##B` is fine.
- The message is bound, never compared: `##Parse("x") => …` is refused. Bind it
  and compare in the arm.

### Or Patterns — Alternatives with `||`

Any two patterns can be joined with `||`. The arm matches when **any** alternative matches;
alternatives are tested left to right and the first one that matches wins.

```zymbol
key = 'P'
?? key {
    'p' || 'P' => { >> "pause" ¶ }
    'q' || 'Q' => { >> "quit" ¶ }
    _          => { >> "other" ¶ }
}
// → pause
```

Alternatives are not limited to literals — ranges, comparisons, idents and list patterns all
combine freely, and an arm may chain three or more:

```zymbol
n = 25
zone = ?? n {
    1..10 || 20..30 => "in range"
    0               => "zero"
    _               => "outside"
}
>> zone ¶    // → in range

v = 150
state = ?? v {
    < 0 || > 100 => "extreme"
    _            => "normal"
}
>> state ¶    // → extreme

d = 6
kind = ?? d {
    1 || 3 || 5 || 7 => "odd"
    2 || 4 || 6 || 8 => "even"
    _                => "out of range"
}
>> kind ¶    // → even

cmd = ["build", "main.zy"]
?? cmd {
    ["run", _] || ["build", _] => { >> "known command" ¶ }
    _                          => { >> "unknown command" ¶ }
}
// → known command
```

> **Note**: For a plain "scalar is one of these literals" test, the list pattern `['p', 'P']`
> (containment, see above) is equivalent to `'p' || 'P'`. `||` is the more general form — it is
> the only way to mix pattern *kinds* in a single arm.

`||` binds only at the top level of an arm, so list elements stay unambiguous: `[1, 2]` is one
list pattern, never two alternatives. To express alternatives inside a list, use a separate arm.

### When no arm matches

A value no arm matches is an **error**, `Runtime error: no pattern matched in match
expression` — whether the `??` gives a value (`r = ?? n { … }`) or is written as a
statement. It is never a silent empty value, and the program does not go on to the next
line. When every value must land somewhere, end with `_ => …`.

Since v0.0.11 `zymbol check` — and `run`, before running — **warns** about a `??` with no
`_` arm, unless its arms cover every value anyway: a Bool with both `#1` and `#0`, or two
comparisons against constants that leave no number out (`< 0` with `>= 0`). The warning does
not change what runs: the error above is still the error, and `!?` still catches it.

> **⚠ Not implemented**: Identifier binding in patterns (`n => n * 2`).

---

## 8. Loops

### Infinite Loop

```zymbol
i = 0
@ {
    i++
    ? i >= 5 { @! }    // break fires before printing → 5 never prints
    >> i " "
}
>> ¶    // → 1 2 3 4
```

### Times Loop — repeat exactly N times

When the loop specifier evaluates to an integer, the body executes **exactly N times**. The specifier is evaluated once and never re-evaluated:

```zymbol
@ 5 { >> "Zz" }
>> ¶    // → ZzZzZzZzZz

@ 100 { >> "*" }
>> ¶    // → (100 asterisks)
```

The counter is implicit — no iterator variable is exposed. Use `@!` to break early if needed:

```zymbol
@ 10 {
    >> "tick " ¶
}
// prints "tick " exactly 10 times
```

**What makes a loop a Times loop is the specifier's *value*, not its shape.** Any
expression that yields an Int is a repeat count — a variable, a call, a
collection size:

```zymbol
reps = 5
@ reps { … }        // 5 times

@ items$# { … }     // once per element, without binding one

count() { <~ 3 }
@ count() { … }     // 3 times — the call happens once
```

An integer count of zero or less runs the body **zero times**. It is a count,
not a condition, so it never falls through to the While form and a negative
number cannot spin forever:

```zymbol
n = -2
@ n { >> "never" ¶ }    // prints nothing
```

A `Bool` — including any comparison — is a condition, re-evaluated on every pass
(see While, below). **Those are the only two possibilities.** A specifier that is
neither a count nor a condition is refused at run time, in every engine, with the
same message:

```zymbol
items = [1, 2, 3]
@ items { … }      // ❌ loop expects a count or a condition, got array

n = 3.5
@ n { … }          // ❌ loop expects a count or a condition, got float
```

Truthiness is deliberately not applied here. It used to be, and the engines did
not agree on what an array or an empty string meant: `@ []` ran zero times in the
tree-walker, forever in the VM, and raised in zyml. Refusing the form is the only
answer that is the same everywhere. To walk a collection use `@ x:items`, and to
count its elements use `@ items$#`.

All three engines decide this the same way; `zyquality/corpus/loops/13_specifier_forms.zy`
covers the forms that run and `zyquality/reject/loops/` the ones that must not.

> **Note**: When the analyzer can tell statically that a specifier is neither a
> count nor a condition, it warns — `loop expects a count or a condition, got [Int]`
> for an array, say. It warns rather than errors because that inference is
> approximate; the engines refuse the form at run time regardless.

### While Loop

```zymbol
n = 1
@ n <= 100 {
    n *= 2
}
>> n ¶    // → 128
```

### For-each over Array

```zymbol
fruits = ["apple", "pear", "grape"]
@ fruit:fruits {
    >> "  - " fruit ¶
}
```

### For-each with a Pattern

A destructuring pattern goes where a single name goes, binding each element
exactly as an assignment would — because it **is** the same pattern language.
What it removes is a line whose only job was to unpack:

```zymbol
pares = [("a", 1), ("b", 2)]

@ par:pares {              @ (k, v):pares {
    (k, v) = par      →        >> k "=" v ¶
    >> k "=" v ¶           }
}
```

Everything the assignment pattern does works here: the rest absorbs, the
wildcard discards, and an array pattern walks an array of arrays.

```zymbol
@ (n, *resto):filas { … }      // the rest keeps the container's shape
@ (_, texto, _):filas { … }    // discard the positions you do not need
@ [a, b]:matriz { … }          // an array pattern, over an array of arrays
```

On a **dictionary** the pattern form is what asks for both halves — `@ k:d` still
yields keys:

```zymbol
@ (clave, valor):d { >> clave " → " valor ¶ }
```

> `@ (` is also how a count loop with a parenthesised specifier begins —
> `@ (n + 1) { }`. The two are told apart by the `:` after the `)`.

### The Iterator Variable and Outer Variables

The iterator of `@ var:iterable` lives in the loop's scope and disappears when
the loop ends — **unless a variable with the same name already exists outside**.
In that case the loop reuses (and overwrites) the outer variable, which then
survives the loop:

```zymbol
@ i:1..3 { >> i ¶ }
// >> i ¶            // ❌ semantic error: 'i' does not exist here

i = 99
@ i:1..3 { >> i ¶ }
>> i ¶               // the outer i was overwritten by the loop
```

> The leftover value is the **last executed** iteration value in both engines
> (v0.0.8 — previously the VM left the first out-of-range value, REFERENCE
> L24). Writes to the iterator variable inside the body do not alter the
> iteration — the loop advances an internal counter. Still, prefer reading the
> value you need inside the loop, or use a different name for the iterator.

### Range Loop (inclusive on both ends)

```zymbol
// 0..N iterates from 0 to N inclusive
@ i:0..4 { >> i " " }
>> ¶    // → 0 1 2 3 4

@ i:1..5 { >> i " " }
>> ¶    // → 1 2 3 4 5
```

### Range with Step

```zymbol
@ i:1..9:2 { >> i " " }
>> ¶    // → 1 3 5 7 9

@ i:0..10:3 { >> i " " }
>> ¶    // → 0 3 6 9
```

### Arithmetic in the Ends

Each end of a range, and its step, is a whole expression of arithmetic: `..` binds
looser than `+ - * / ^`, so no parentheses are needed.

```zymbol
first = 1
last = 4
@ i:first + 1..last - 1 { >> i " " }
>> ¶    // → 2 3

n = 3
@ i:0..n * 3:n - 1 { >> i " " }
>> ¶    // → 0 2 4 6 8
```

### Reverse Range with Step

```zymbol
@ i:10..1:3 { >> i " " }
>> ¶    // → 10 7 4 1

@ i:5..0:1 { >> i " " }
>> ¶    // → 5 4 3 2 1 0
```

> **There is no empty range.** A range infers its direction from its endpoints,
> so `2..1` is not "nothing to do" — it is the two-element descending range
> `2, 1`. That matters when an endpoint is computed:
>
> ```zymbol
> list = [42]
> @ i:2..list$# { >> list[i] ¶ }    // ❌ index 2 for array of length 1
> ```
>
> The usual intent — *walk the rest of the list* — needs an explicit guard,
> because with a one-element list the range runs backwards off the front:
>
> ```zymbol
> ? list$# >= 2 {
>     @ i:2..list$# { >> list[i] ¶ }
> }
> ```
>
> The analyzer warns whenever a range's endpoints are not both integer
> literals, since that is exactly when the direction cannot be read off the
> source.

### For-each over String (char by char)

```zymbol
@ c:"hello" { >> c "-" }
>> ¶    // → h-e-l-l-o-
```

### Break and Continue

```zymbol
@ i:1..10 {
    ? i % 2 == 0 { @> }    // @> continue
    ? i > 7 { @! }          // @! break
    >> i " "
}
>> ¶    // → 1 3 5 7
```

### Labeled Loops

Labels use the `@:name` prefix — the colon is required. Break out with `@:name!`, continue with `@:name>`.

```zymbol
// Labeled infinite loop
count = 0
@:outer {
    count++
    ? count >= 3 { @:outer! }
}
>> count ¶    // → 3

// Labeled for-each — @:outer> skips the rest of the outer body
@:outer i:1..4 {
    @ j:1..4 {
        ? j == 2 { @:outer> }
        >> "{i}{j} "
    }
}
>> ¶    // → 11 21 31 41

// Multiple nested labels
@:a i:1..3 {
    @:b j:1..3 {
        ? j == 2 { @:b> }        // continue @:b
        @:c k:1..3 {
            ? i == 2 && k == 2 { @:a! }  // break @:a
            >> "{i}{j}{k} "
        }
    }
}
>> ¶    // → 111 112 113 131 132 133 211

// Without explicit labels (nested break via flag)
found = #0
@ i:0..4 {
    @ j:0..4 {
        ? i + j == 6 {
            found = #1
            @!
        }
    }
    ? found { @! }
}
>> found ¶    // → #1
```

| Syntax | Meaning |
|--------|---------|
| `@:name { }` | Labeled loop declaration |
| `@:name!` | Break out of loop `name` |
| `@:name>` | Continue (next iteration of) loop `name` |
| `@!` | Break innermost loop |
| `@>` | Continue innermost loop |

### Where a break or continue is legal

Both rules are checked statically, by `zymbol check`, `zymbol run` and `zymbol build`
alike, and in every engine. A program that breaks either one does not run at all.

**1. There has to be a loop.** `@!` and `@>` need an enclosing `@` block:

```zymbol
@!                          // ✗ error: '@!' outside a loop
```

**2. A label has to resolve to an *enclosing* loop.** Declared elsewhere in the file is not
enough:

```zymbol
@:outer i:1..3 { @:nope! }  // ✗ error: no enclosing loop is labelled 'nope'
                            //   help: labels in scope here: 'outer'

@:first i:1..2 { }
@:second j:1..2 { @:first! } // ✗ 'first' is a sibling, not an ancestor
```

**A function or lambda body is a boundary.** A callee does not see the caller's loops, so
this is an error even though the only call happens inside a loop:

```zymbol
bad() { @! }                // ✗ error: '@!' outside a loop
@ i:1..3 { bad() }

ok() { @ j:1..3 { @! } }    // ✓ the loop is the function's own
@ i:1..3 { ok() }
```

> Before v0.0.9 neither rule was checked and the engines disagreed: the tree-walker
> unwound *every* enclosing loop and carried on, the VM refused to compile, and the
> browser engine ended the program — none of them said why. See REFERENCE.md L29.

`@~` (sleep) is **not** subject to either rule. It pauses execution without touching the
loop's control flow, so it is legal anywhere, including at top level.

---

## 9. Functions

### Declaration

```zymbol
// Simple function with return
add(a, b) { <~ a + b }

// Multiple statements
factorial(n) {
    ? n <= 1 { <~ 1 }
    <~ n * factorial(n - 1)
}

>> add(3, 4) ¶         // → 7
>> factorial(5) ¶      // → 120
```

### Output Parameters `<~`

Output params are passed by reference — the function can modify them. The mark is written
**both in the signature and at the call site**, and is required in both: `f(x)` would not
tell the reader that `x` comes back changed (REFERENCE.md L36).



```zymbol
// Output param only (modifies caller's variable)
increment(counter<~) {
    counter = counter + 1
}

x = 0
increment(x<~)
>> x ¶    // → 1

// Output param + return value (simultaneous)
get_and_increment(val<~) {
    val = val + 1
    <~ val
}

n = 5
result = get_and_increment(n<~)
>> "result=" result " n=" n ¶    // → result=6 n=6

// Multiple output params
swap(a<~, b<~) {
    tmp = a
    a = b
    b = tmp
}

x = 10
y = 20
swap(x<~, y<~)
>> "x=" x " y=" y ¶    // → x=20 y=10
```

#### The parameter *is* the caller's variable

While the call lasts, an output parameter is the caller's own variable — lent to the
function, not copied into it and copied back. Three things follow from that (v0.0.10):

- **Writing one element costs what the element costs.** `put(t<~, i, v) { t[i]$~ v }` does
  not copy `t`, however large it is.
- **What the function wrote before it failed is written.** There is no copy to go back to.
- **One variable cannot be two output arguments of one call.** `h(e<~, e<~)` is a semantic
  error — `'e' is given to 'h' as an output argument twice`. Passing it once as output and
  once by value is an ordinary call: the by-value argument holds what the variable held
  before the call.

```zymbol
fill(a<~) {
    a$+ 99
    x = [1]
    y = x[5]          // fails here: there is no fifth element
    a$+ y
}

d = [1, 2, 3]
!? {
    fill(d<~)
} :! {
    >> "failed" ¶    // → failed
}
>> d ¶    // → [1, 2, 3, 99]
```

Module state is the one exception. Passed as `<~` to a function of its own module it is
**copied**, because every function of that module can see the original while the call
lasts. The copy is written back when the call returns, and dropped if it fails.

#### Choosing between `<~` parameters and a tuple return

Both get several values out of a function. They say different things:

```zymbol
// tuple return — the function computes new values
step(seed) { <~ (seed * 7 % 11, seed + 1) }
(value, next) = step(3)
>> "value=" value " next=" next ¶     // → value=10 next=4

// output params — the function updates values the caller already holds
advance(seed<~, count<~) {
    seed  = seed * 7 % 11
    count = count + 1
}
seed  = 3
count = 0
advance(seed<~, count<~)
>> "seed=" seed " count=" count ¶     // → seed=10 count=1
```

Use the **tuple return** when the values are results the caller did not have before, and
the call reads as an expression. Use **`<~` parameters** when the caller already owns the
variables and the call is an instruction to update them — the reader then sees the updated
names at the call site instead of a destructuring pattern that has to be matched up
positionally.

> **`~` is not `<~`.** `p~` is a *working copy*: the body may reassign it freely and the
> caller's argument is untouched. The single `<` mark is what makes the change travel back.
> Both marks work in all three engines as of v0.0.9 (REFERENCE.md L35).
>
> **A `<~` slot needs a variable, not an expression.** `g(2 + 3)` where `g` declares `g(b<~)`
> is a semantic error: `<~` writes back into the caller's variable, and an expression gives
> it nowhere to write. Assign it to a variable first. Every engine refuses it as of v0.0.9
> (REFERENCE.md L34).

### Function Scope

A named function is a **self-contained space**. It does not read the file it is
written in — a value crosses into it as a parameter, and in no other way:

```zymbol
global = 100

test() {
    <~ global + 1     // ❌ 'global' is not in scope here
}
```
```text
error: 'global' is read from outside this function
  = help: a function is a self-contained space: a value crosses into it as a
    parameter, never by being in view — pass 'global' as one
```

Pass it:

```zymbol
global = 100
sumar(base, n) { <~ base + n }

>> sumar(global, 1) ¶     // → 101
```

A write inside the call stays inside it. `p~` marks a **working copy**: the body
may reassign that parameter freely and the caller's variable is untouched. Only
`<~`, written at the signature *and* at the call site, sends a change back — see
"Output Parameters" above.

```zymbol
sube(n~) {
    n = n + 1
    <~ n
}

x = 5
>> sube(x) ¶     // → 6
>> x ¶           // → 5
```

The caller's `x` never moved: `n~` gave the body a copy to work on.

A name with `_` is no different. What a function writes to `_x`, or takes as a
parameter `_x`, is its own, whether or not the file has an `_x` too:

```zymbol
_n = 1
next(a) {
    _n = a + 1
    <~ _n
}
>> next(5) " " _n ¶     // → 6 1
```

And calling a lambda is reading the variable that holds it, so a function does not
call one that the file holds. It takes it as a parameter:

```zymbol
double = (n -> n * 2)
twice(f, n) { <~ f(f(n)) }
>> twice(double, 3) ¶   // → 12
```

Until v0.0.13 `double(n)` ran inside a function, and `xs$> double` did not.

> **Exception — constants pierce the isolation.** Top-level `:=` constants are
> globally scoped by design: they are readable (never writable) inside any
> function, at any call depth. See "Constant Scope" in section 4.
>
> ```zymbol
> PI := 3.14
> area(r) { <~ r * r * PI }   // ✓ PI is visible; r * r * PI works
> >> area(2) ¶                 // → 12.56
> ```

**Module state is the other thing.** A module's own functions share its variables
and their writes persist from one call to the next (section 12). That difference
— a parameter that arrives and a module variable that stays — is what makes one
of them a value and the other state.

### Functions as First-Class Values

A named function is a value: assign it, pass it, put it in an array.

```zymbol
dup(x) { <~ x * 2 }

f = dup
>> f(5) ¶            // → 10
>> [1,2,3]$> f ¶     // → [2, 4, 6]
```

**Nothing is captured**, and there is nothing to capture: a named function cannot
read the surrounding scope in the first place. Both ways of reaching it — calling
it directly, and calling it through a name that holds it — behave identically.

> Earlier versions of this guide described a function as capturing the file's
> variables by value, and a function used as a value as capturing the scope at
> the point of assignment. Both described the engine as it was before the
> isolation was restored; neither example compiles today.

> Lambdas are the other case and section 10 is where they live: a lambda is a
> **light** environment, so it *does* read the scope it is written in.

### Where Functions Can Be Called

All patterns below are verified in both tree-walker and VM:

```zymbol
classify(n) {
    ? n % 15 == 0 { <~ "FizzBuzz" }
    _? n % 3  == 0 { <~ "Fizz" }
    _? n % 5  == 0 { <~ "Buzz" }
    _ { <~ n }
}
double(x) { <~ x * 2 }
is_big(x) { <~ x > 10 }

// Direct assignment
r = classify(9)              // = "Fizz"

// In output — any position
>> classify(15) ¶            // → FizzBuzz
>> "res=" classify(6) ¶      // → res=Fizz
>> classify(3) " and " classify(5) ¶   // → Fizz and Buzz

// As a condition
? is_big(20) { >> "big" ¶ }    // → big

// As match subject
label = ?? classify(6) {
    "Fizz" => "mult of 3"
    "Buzz" => "mult of 5"
    _      => "other"
}

// Nested (composition)
r = double(double(3))        // = 12

// Arithmetic with function calls
r = double(4) + double(3)    // = 14

// Inside loop body
sum = 0
@ i:1..5 { sum = sum + double(i) }
>> sum ¶    // → 30

// Factory (function returning lambda)
make_adder(n) { <~ x -> x + n }
add5 = make_adder(5)
>> add5(10) ¶    // → 15

// Inside HOF — named functions accepted directly
nums = [1, 2, 3, 4, 5, 6]
r = nums$> double                    // ✅ direct reference
r = nums$| is_big                    // ✅ direct reference
r = nums$> (x -> double(x))         // ✅ wrapper also valid
```

### Anti-patterns

```zymbol
// A named function in a HOF slot takes no parentheses: '(' opens a lambda
r = nums$> (double)      // ❌ "expected '->' in lambda expression"
r = nums$> double        // ✅ direct reference
r = nums$> (x -> double(x))   // ✅ explicit lambda
```

> Postfix operators in `>>` were an anti-pattern until v0.0.7 and are not one now:
> `>> arr$# ¶` is correct, and parentheses remain valid for grouping (REFERENCE.md L1).

### Named Function vs Lambda — When to Use Each

| Need | Use |
|------|-----|
| Reusable logic | Named function `fn(params) { }` |
| Recursion | Named function (lambdas cannot self-reference) |
| Read a value from the surrounding scope | Lambda `x -> expr` — a named function cannot; pass it as a parameter |
| Pass as argument (first-class) | Named function directly OR lambda |
| Return from another function | Named function OR lambda |
| HOF operand | Named function directly: `arr$> double` |

---

## 10. Lambdas and Closures

### Basic Lambda

```zymbol
double = x -> x * 2
add = (a, b) -> a + b
square = x -> x * x

>> double(5) ¶    // → 10
>> add(3, 7) ¶    // → 10
```

### Block Lambda (explicit return)

```zymbol
describe = x -> {
    ? x > 0 { <~ "positive" }
    _? x < 0 { <~ "negative" }
    <~ "zero"
}

>> describe(5) ¶     // → positive
>> describe(-3) ¶    // → negative
>> describe(0) ¶     // → zero
```

A block that ends without reaching a `<~` gives `##_`, exactly as a named function
does — so a block lambda can be a callback called for what it does:

```zymbol
avisa = x -> { >> "visto " x ¶ }

avisa(1)                 // → visto 1
v = avisa(2)             // → visto 2
>> (v == ##_) ¶          // → #1
```

> Until v0.0.10 the tree-walker refused this — `block lambda must use <~ to
> return value` — where the VM and the browser engine went on.

### Zero-Parameter Lambda — a thunk

A lambda may take no parameters at all. Both bodies work:

```zymbol
answer = () -> { <~ 42 }
uno    = () -> 1

>> answer() ¶     // → 42
>> uno() ¶        // → 1

// Deferred work, stored and called later
acciones = [() -> 1, () -> 2]
>> (acciones[1])() ¶    // → 1
```

`()` is unambiguous here: there is no empty tuple in Zymbol, and a call's
parentheses always follow a callable, so `() ->` can only begin a lambda.

> New in v0.0.9. It already ran in the browser engine; the tree-walker and the
> VM rejected it at parse time, which is the kind of disagreement only a
> cross-engine run surfaces (`tests/scripts/engine_compare.sh`).

### Closures — Capturing Outer Scope

Lambdas capture variables from the scope where they are created:

```zymbol
multiplier = 3
triple = x -> x * multiplier   // captures 'multiplier'

>> triple(7) ¶    // → 21

// Closure factory
make_adder(n) { <~ x -> x + n }

add10 = make_adder(10)
add20 = make_adder(20)
>> "add10(5)=" add10(5) ¶    // → add10(5)=15
>> "add20(5)=" add20(5) ¶    // → add20(5)=25
```

### Lambdas as First-Class Values

```zymbol
// Store in variable
fn_ref = x -> x * x

// Store in array
ops = [x -> x+1, x -> x*2, x -> x*x]
>> ops[1](5) ¶    // → 6
>> ops[2](5) ¶    // → 10
>> ops[3](5) ¶    // → 25

// Pass as argument
apply(f, x) { <~ f(x) }
>> apply(x -> x * 3, 7) ¶    // → 21
```

---

## 10b. Evaluation Order and Capture Semantics

### Argument Evaluation Order

Function and lambda arguments are always evaluated **left-to-right**:

```zymbol
log = ""
tag = (s -> { log = "{log}{s}"  <~ s })

concat(a, b) { <~ "{a}{b}" }
result = concat(tag("A"), tag("B"))
>> result ¶    // → AB  (A evaluated first, then B)
```

This applies to all call forms: named functions, lambda calls, method calls, and collection operators.

### Lambda Capture: By Value at Creation

When a lambda is created, it captures a **snapshot** of each referenced outer variable. Subsequent mutations to those outer variables do not affect the captured copies:

```zymbol
a = 5
getA = (dummy -> a)    // captures a = 5
a = 99
>> getA(0) ¶           // → 5  (snapshot, not a live reference)
```

Only variables actually **referenced** inside the lambda body are captured — unreferenced outer variables are not copied.

### Loop Closures — Each Iteration Gets Its Own Snapshot

Because capture is by value at creation time, lambdas created in different loop iterations capture the loop variable's value at that moment — not a shared mutable reference:

```zymbol
fns = []
@ i:1..3 {
    f = (x -> x + i)    // captures the current value of i
    fns = fns$+ f
}
f1 = fns[1]
f2 = fns[2]
f3 = fns[3]
>> f1(10) ¶    // → 11  (captured i = 1)
>> f2(10) ¶    // → 12  (captured i = 2)
>> f3(10) ¶    // → 13  (captured i = 3)
```

This contrasts with Python's late-binding default loops, where all closures would share the final value of `i`.

### Writes to Captured Variables Stay Local

Assigning to a captured variable inside a lambda modifies the lambda's **local copy** only — it does not write back to the outer scope:

```zymbol
counter = 0
bump = (dummy -> { counter = counter + 1  <~ counter })
>> bump(0) ¶    // → 1  (local copy goes from 0 to 1)
>> counter ¶    // → 0  (outer counter unchanged)
```

To share mutable state across calls, use a named function with a module-level variable or pass the value as an output parameter (`<~`).

### Named Functions vs Lambdas

They are **not** the same environment, and that is the difference to carry:

| | reads the scope it is written in | a write inside it escapes |
|---|---|---|
| named function | **no** — it is a *strong* environment | no |
| lambda | **yes**, by value at creation — it is *light* | no |

```zymbol
x = 42

ojea = () -> x     // a lambda is light: it reads the file it sits in
>> ojea() ¶        // → 42
```

The same body as a named function does not compile, and the message says what to
do instead:

```zymbol
x = 42
peek() { <~ x }    // ❌ error: 'x' is read from outside this function
                   //    = help: … pass 'x' as one
```

> **This took two reversals to settle, and both are worth knowing** because
> programs were written around each of them.
>
> Until **2026-08-24** the two ways of reaching one named function disagreed: a
> direct call was *isolated* and the same function taken as a value *captured*.
> With `base = 10` and `adder(n) { <~ n + base }`, `adder(5)` was a runtime error
> while `f = adder` followed by `f(5)` gave `15` — one body meaning two things,
> with nothing in the source saying which one you were looking at
> (`ERROR-ZYB-002`).
>
> That was closed by making **both** paths capture. On **2026-09-13** it was
> closed the other way instead, which is the state above: **both paths are
> isolated**. The incoherence is gone either way; what the second reading also
> keeps is the rule that a function's inputs are visible at its call site.

**What remains true of both** is that neither lets a write escape, and that a
lambda's read is a snapshot: it takes the value at creation, so a later change to
that variable does not reach it.

**Module state is the other thing.** A module's functions *share* its variables
and their writes persist — that is what module state is for, and it is the only
shared mutable state the language has. A script's file variables are captured
by its lambdas, not shared.

---

## 11. Arrays

### Creation and Access

```zymbol
arr = [10, 20, 30, 40, 50]
>> arr ¶           // → [10, 20, 30, 40, 50]
>> arr[1] ¶        // → 10 (1-indexed: first element)
>> arr[3] ¶        // → 30
```

> **Index rules**: Zymbol uses **1-based indexing**. `arr[1]` is the first element,
> `arr[2]` the second, etc. **Index 0 is a runtime error** (`runtime error: index 0 is invalid`).
>
> **Negative indices**: `arr[-1]` returns the last element, `arr[-2]` the second-to-last, etc.
> Negative indices are symmetric mirrors of positive ones: `arr[1]` and `arr[-1]` are the
> first and last elements respectively.

### Why 1-based Indexing

Zymbol uses 1-based indexing by deliberate design choice, not as an oversight.

**Mathematical alignment.** Sequences in mathematics, linear algebra, and statistics are conventionally 1-indexed. A vector `v` has components `v₁, v₂, …, vₙ`. Zymbol follows that convention so that translating formulas to code requires no mental offset adjustment.

**Human readability.** "The first element" maps directly to index `1`. There is no conceptual gap between the ordinal position a person names and the index they write.

**Symmetry of positive and negative indices.** The positive and negative index spaces are symmetric mirrors:

```
arr = [A, B, C, D, E]
       1  2  3  4  5    (positive)
      -5 -4 -3 -2 -1    (negative)
```

`arr[1]` and `arr[-5]` both refer to `A`; `arr[5]` and `arr[-1]` both refer to `E`. This holds for any length: `arr[arr$#]` and `arr[-1]` are always the last element.

In 0-based systems, negative indices require a separate offset calculation. Here the symmetry is exact.

**Natural loop patterns.** Iterating over an array reads without adjustment:

```zymbol
arr = [10, 20, 30]
@ i:1..arr$# {
    >> arr[i] ¶    // i=1 → 10, i=2 → 20, i=3 → 30
}
```

In 0-based systems, the same loop would require `0..(arr$#-1)` or similar.

**Index 0 is always an error.** There is no "zero-th element". Accessing `arr[0]` raises `##Index` immediately, which makes accidental off-by-one bugs explicit rather than silently returning a wrong value.

### Length

```zymbol
arr = [10, 20, 30, 40, 50]
len = arr$#
>> len ¶        // → 5
>> arr$# ¶      // → 5  (no parentheses needed in >>)
```

### Append, Insert, Remove, Contains, Slice

```zymbol
arr = [1, 2, 3, 4, 5]

// $+ — append, returns new collection
arr = arr$+ 6
>> arr ¶    // → [1, 2, 3, 4, 5, 6]

// $+[i] — insert at position (1-based)
arr2 = arr$+[2] 99
>> arr2 ¶    // → [1, 99, 2, 3, 4, 5, 6]

// $- val — remove first occurrence by value
arr3 = arr$- 3
>> arr3 ¶    // → [1, 2, 4, 5, 6]

// $-- val — remove all occurrences by value
arr4 = [1, 2, 3, 2, 4]$-- 2
>> arr4 ¶    // → [1, 3, 4]

// $-[i] — remove at index (1-based)
arr5 = arr$-[1]
>> arr5 ¶    // → [2, 3, 4, 5, 6]

// $-[start..end] — remove range, 1-based inclusive start, inclusive end
arr6 = arr$-[2..3]
>> arr6 ¶    // → [1, 4, 5, 6]

// $-[start:count] — remove range, count-based (alternative syntax)
arr6b = arr$-[2:2]
>> arr6b ¶    // → [1, 4, 5, 6]  (identical result to $-[2..3])

// $? — contains
has = arr$? 3
>> has ¶    // → #1

// $?? — find all indices (returns 1-based positions)
pos = [1, 2, 1, 3, 1]$?? 1
>> pos ¶    // → [1, 3, 5]

// $[..] — slice, 1-based inclusive start, inclusive end
sl = arr$[1..3]
>> sl ¶    // → [1, 2, 3]

// $[start:count] — slice count-based (alternative syntax)
sl2 = arr$[1:3]
>> sl2 ¶    // → [1, 2, 3]  (identical result)
```

### Negative Indices and Symmetric Slices

Negative indices count from the end. `arr[-1]` is the last element, symmetric to `arr[1]`
(the first). This makes end-relative access natural without knowing the length in advance.

```zymbol
arr = [10, 20, 30, 40, 50]

>> arr[1] ¶        // → 10 — first element
>> arr[-1] ¶       // → 50 — last element  (mirror of arr[1])
>> arr[-2] ¶       // → 40 — second-to-last
```

> Accessing `arr[0]` is a **runtime error**: `index 0 is invalid — Zymbol uses 1-based indexing`.

Combining a positive start with a negative end gives **symmetric slices** `arr$[k..-k]`:

```zymbol
arr = [10, 20, 30, 40, 50]

>> arr$[1..-1] ¶   // → [10, 20, 30, 40, 50] — full array
>> arr$[2..-2] ¶   // → [20, 30, 40]          — strip first and last
>> arr$[3..-3] ¶   // → [30]                  — center element only
```

The pattern `$[k..-k]` naturally expresses "drop k elements from each end". When the window
collapses to nothing (e.g. `$[4..-4]` on a 5-element array), the result is an empty array.

A bound is an arithmetic expression — in a slice and in a removal alike — and needs no
parentheses: `..` and `:` separate the bounds, they are never part of one.

```zymbol
arr = [10, 20, 30, 40, 50]
i = 3

>> arr$[i - 1..i * 1 + 1] ¶   // → [20, 30, 40]
>> arr$-[i - 1] ¶             // → [10, 30, 40, 50]
>> arr$-[i - 1:2] ¶           // → [10, 40, 50]
```

> **Note**: All collection operators return a new collection. Assign back to the
> same variable: `arr = arr$+ 4`. `$+` can be chained directly:
> ```zymbol
> arr = arr$+ 5$+ 6$+ 7    // ✅ chains left-to-right → [1,2,3,5,6,7]
> ```
> So can `$-`, `$--`, `$?`, `$??`, `$/` and `$*`: `arr$- 5$- 6` takes out a 5 and then a 6,
> and `"a,b,c"$/ ","$#` is 3. The value ends at the next `$`; one that needs a `$` of its
> own goes in parentheses, `arr$- (b$#)`.

### Sort

`$^+` sorts ascending and `$^-` sorts descending. Both return a **new array**; the
original is unchanged. The `^` prefix means "order"; `+` and `-` indicate direction.

```zymbol
arr = [3, 1, 4, 1, 5, 9, 2, 6]

// Natural ascending order
asc = arr$^+
>> asc ¶    // → [1, 1, 2, 3, 4, 5, 6, 9]

// Natural descending order
desc = arr$^-
>> desc ¶   // → [9, 6, 5, 4, 3, 2, 1, 1]
```

Works on texts and characters too — **by code point**, not by language: the same
order in every engine and on every machine. Upper case goes before lower case, and
`Ё` (U+0401) before `А` (U+0410):

```zymbol
words = ["banana", "apple", "cherry", "date"]
>> words$^+ ¶    // → [apple, banana, cherry, date]
>> words$^- ¶    // → [date, cherry, banana, apple]
>> ["b", "A", "a", "B"]$^+ ¶    // → [A, B, a, b]
>> ['b', 'A', 'a']$^+ ¶         // → [A, a, b]
```

A text that is a number is still a text here: `$^+` does **not** use the numeric
reading of `<`, because mixed with other texts that reading is not a total order
(see [Comparison](#comparison)), and a sort over it would depend on the order its
input came in. To order numbers, convert them first:

```zymbol
t = ["10", "9", "100"]
>> t$^+ ¶                       // → [10, 100, 9]
>> (t$> (s -> #|s|))$^+ ¶       // → [9, 10, 100]
```

The natural order exists between numbers (Int and Float together), between texts,
between characters and between Bools. Anything else — arrays, tuples, dictionaries,
or a `#[…]` that mixes kinds — is a `##Type` error, raised before anything moves,
naming the first element and the first one that cannot meet it —
*`$^+ cannot order Array and Array`*, with the guidance
*`help: give the order with a comparator: $^ (a, b -> …)`* on the next line:

```zymbol
m = [[2, 0], [1, 5]]
!? { >> m$^+ ¶ } :! ##Type { >> "refused" ¶ }   // → refused
>> m$^ (a, b -> a[1] < b[1]) ¶                 // → [[1, 5], [2, 0]]
```

**Custom comparator** — use `$^` (no `+`/`-`) with a two-argument lambda that returns
`#1` if the first element should come before the second. The direction is encoded
entirely in the comparator (`<` for ascending, `>` for descending). It must answer a
**Bool**: `$^ (a, b -> a - b)` is a runtime error, not a sort that reads `0` as false
and any other number as true — there is no truthiness. Required for
sorting named or positional tuple arrays by field:

```zymbol
db = [
    #(name: "Carla", age: 28),
    #(name: "Ana",   age: 25),
    #(name: "Bob",   age: 30)
]

// Sort by age ascending (< means ascending)
by_age = db$^ (a, b -> a.age < b.age)
>> by_age[1].name ¶    // → Ana

// Sort by name descending (> means descending)
by_name_desc = db$^ (a, b -> a.name > b.name)
>> by_name_desc[1].name ¶    // → Carla
```

**`$^` is stable**: elements the comparator calls equal keep their input order. With a
strict comparator (`<`, `>`) a tie answers `#0` both ways, and the pair stays as it
was. A non-strict one (`<=`, `>=`) gives the same order. The comparator is asked
again with the two swapped only when it answers `#0`, so it may be called more than
once for a pair. All three engines ask the same pairs in the same order. It is a
merge sort: about n log n comparisons, so sorting 4000 elements with a comparator
costs about what the natural order costs, not 4000² calls.

```zymbol
team = [
    #(name: "Zara", score: 88),
    #(name: "Inti", score: 72),
    #(name: "Luna", score: 95),
    #(name: "Omar", score: 72)
]
ranked = team$^ (a, b -> a.score > b.score)
>> ranked[3].name " " ranked[4].name ¶    // → Inti Omar
```

> **Note**: `$^+` and `$^-` are for **primitive arrays** (numbers, strings) without a
> custom comparator. For named or positional tuple arrays, use `$^` with a lambda.
> `$^` with a lambda on a primitive array is also valid when you need custom ordering.

### Declaring a mix — `#[…]`

`[…]` is homogeneous and gets checked; a deliberate mix is **declared** with
`#[…]` and is not checked. **They are the same type** and every operator behaves
the same — `[1, 2] == #[1, 2]`:

```zymbol
mixto = #[#0, 1, '2', "tres", 4.0]
homog = [1, 2, 3]
>> mixto#? ¶       // → (##[, 5, [#0, 1, 2, tres, 4])
>> homog#? ¶       // → (##], 3, [1, 2, 3])
```

`#?` tells them apart — `##]` when the elements are all one type, `##[` when
they are not — and **that is not a second type**. It is read from what the array
*holds when asked*, never from how the literal was written, which is also the
question a caller actually has. So an array out of `json::decode` answers `##[`
with no mark anywhere in the program, and taking the mix out of a `#[…]` leaves
something that answers `##]`, because one element is not a mix:

```zymbol
sin_mezcla = #[1, "dos"]$-[2]
>> sin_mezcla " " (sin_mezcla#?)[1] ¶   // → [1] ##]
```

What `[…]` refuses, and what the refusal now names:

```text
[1, "dos", 3.0]
error: array element 2 has type String, but expected Int (same as first
       element) — write `#[…]` if the mix is deliberate
```

This is what closes the hole the rule used to leave: `json::decode` hands back a
heterogeneous array, and until `#[…]` existed there was no way to *write* one —
the language could produce a value it could not spell.

The analyser warns when a `#[…]` turns out homogeneous, which keeps the escape
hatch in its place:

```text
h = #[1, 2, 3]
warning: this `#[…]` has no mixed types: every element is Int
help: use `[…]` — `#[…]` is for declaring a mix that is deliberate
```

### Element Update — the rule of the result

Arrays are mutable, and `$~` is how an element changes. **There is no indexed
assignment**: `arr[2] = 99` is an error, because `=` means "this NAME now holds
this value" and `arr[2] = 99` names nothing — it reaches inside a structure and
changes a part. Two different operations under one sign.

Which of the two `$~` does is decided by **what happens to its result**:

- the result is **used** — assignment, argument, `>>`, condition, chaining —
  so the operator **builds**, and the original is untouched;
- the result is **discarded** — the `$` is the whole statement — so it
  **modifies in place**.

The two cases are disjoint and are told apart by looking at the syntax. And
discarding the result has no other possible use: if you were going to throw it
away, you meant to modify.

```zymbol
arr = [10, 20, 30, 40, 50]

// The result is DISCARDED → modifies in place
arr[2]$~ 99
>> arr ¶    // → [10, 99, 30, 40, 50]

arr[1]$~ (arr[1] + 5)
>> arr ¶    // → [15, 99, 30, 40, 50]

// The result is USED → builds; the original is unchanged
arr2 = arr[2]$~ 0
>> arr ¶    // → [15, 99, 30, 40, 50]  (unchanged)
>> arr2 ¶   // → [15, 0, 30, 40, 50]

// Deep update — a nav path [i>j>…] selects a nested element, and follows the
// same rule
m  = [[1, 2], [3, 4]]
m2 = m[1>2]$~ 99      // result used → builds
>> m ¶                // → [[1, 2], [3, 4]]   (unchanged)
>> m2 ¶               // → [[1, 99], [3, 4]]
m[1>2]$~ 99           // result discarded → modifies
>> m ¶                // → [[1, 99], [3, 4]]
```

And what no longer exists:

```text
arr[2] = 99
error: indexed assignment does not exist: 'arr[…] =' is not a form of Zymbol
help: use 'arr[i]$~ value' to modify in place — '=' gives a value to a NAME,
      '$~' changes part of a collection
```

> **`$~` takes a whole expression as its value** — arithmetic, juxtaposition and
> all — because `arr[i]$~ v` is an assignment: `arr[1]$~ arr[1] + 5` and
> `d["a"]$~ "hola " nombre` both do what they look like. Parentheses are allowed
> and never wrong.
>
> Until v0.0.9 it took one postfix expression and the rest of the line became a
> separate statement, so `d["a"]$~ "" v` assigned `""` and dropped `v` in
> silence. See COLLECTIONS.md § 1.

> The whole editing family follows the rule of the result — `$+`, `$++`, `[i]$~`,
> `$-`, `$--`, `$-[i]`, `$^+`, `$^-`, `$^`. The consulting half never modifies
> anything: `$#`, `$?`, `$??`, `$[..]`, `$>`, `$|`, `$<`, `$/`, `$*`, `$~~`.

> The deep form works in both engines (compiled to the `DeepSet` instruction in the
> VM). Ranges (`..`) are not supported in a `$~` path — only scalar steps.

> **Value semantics**: assigning an array to a new variable creates an independent
> copy. Modifying one does not affect the other:
> ```zymbol
> a = [1, 2, 3]
> b = a
> a[1]$~ 99
> >> a ¶    // → [99, 2, 3]
> >> b ¶    // → [1, 2, 3]   ← b is unaffected
> ```

### Iterating

```zymbol
nums = [10, 20, 30]
@ n:nums {
    >> n " "
}
>> ¶    // → 10 20 30
```

### Nested Arrays (Matrices)

```zymbol
matrix = [[1,2,3], [4,5,6], [7,8,9]]
>> matrix[2] ¶       // → [4, 5, 6]
>> matrix[2>3] ¶     // → 6
```

> **`>` is what goes between the steps.** One bracket group addresses one
> element, however deep it lies; the chained `matrix[2][3]` is refused, for
> reading as well as for writing. See
> [§11c Refused: chained `arr[i][j]`](#refused-chained-arrij).
>
> **⚠ `[…]` is homogeneous** — every element must be the same type, and the
> analyser checks it. A deliberate mix is *declared* with `#[…]`, which is the
> same type and is not checked — see **Declaring a mix — `#[…]`** above.

---

## 11b. Destructuring Assignment

Unpack arrays or tuples into individual variables in a single statement.

### Array Destructuring

```zymbol
arr = [10, 20, 30, 40, 50]

// Basic — the last name absorbs whatever is left over
[a, b, c] = arr          // a=10  b=20  c=[30, 40, 50]

// Exactly as many names as values — nothing is left to absorb
[d, e, f] = [1, 2, 3]    // d=1  e=2  f=3

// Fewer values than names — the last one gets ##_ (Unit)
[g, h, i] = [1, 2]       // g=1  h=2  i=##_

// Rest collector — *name is always a collection, even of one element or none
[first, *rest] = arr     // first=10  rest=[20, 30, 40, 50]

// Discard with _
[x, _, z] = [1, 2, 3]   // x=1  z=3
```

**The last name of a pattern absorbs the remainder** — `##_` when nothing remains, the bare
value when exactly one does, and a collection when several do. Destructuring therefore never
fails on a length mismatch: with two names there is always somewhere to put the rest. The
absorbed remainder keeps the shape of the container it came from, so an array yields an
array and a tuple yields a tuple.

The rule has no exceptions, including the one-name case: `[solo] = arr` binds the whole
array, saying what `x = arr` already said.

Use `*rest` when the binding must be a collection whatever the length — that is the
difference the mark buys:

```zymbol
[a, b, c]  = [1, 2, 3]   // c = 3     — a bare value
[a, b, *c] = [1, 2, 3]   // c = [3]   — a collection of one
[a, b, *c] = [1, 2]      // c = []    — empty, not ##_
```

> **Nothing is discarded implicitly.** Every value ends up under some name; dropping one is
> your own act — call it `_something` (the analyzer already treats a `_` prefix as
> deliberately unused) or end its life with `\name`. In the last position `_` absorbs the
> remainder without binding it.

### Positional Tuple Destructuring

```zymbol
point = (100, 200)
(px, py) = point         // px=100  py=200

triple = (1, 2, 3)
(h, *tail) = triple      // h=1  tail=(2, 3) — a tuple, like its container
```

**This is the form that receives a multi-value return.** A function returns several values
as a tuple, and the tuple is taken apart by the tuple pattern — the receiver mirrors the
sender:

```zymbol
divmod(a, b) { <~ (a /! b, a % b) }

(q, r) = divmod(17, 5)
>> "q=" q " r=" r ¶      // → q=3 r=2
```

Note that the tuple is built by the **comma**, not by the parentheses: `<~ (7)` returns the
Int `7` grouped, not a one-element tuple.

> **The pattern is typed**: `[ … ]` takes an array and `( … )` takes a tuple. Receiving one
> with the other's pattern is an error — `[q, r] = divmod(…)` above would fail, because
> `divmod` returns a tuple. Write the shape the function returns. See REFERENCE.md L32.

For a function whose values are better named than positioned, or that updates values the
caller already holds, see [Output Parameters `<~`](#output-parameters-) in §9 — that is the
other way to get several values out, and it needs no destructuring at all.

### Dictionary Destructuring

```zymbol
person = #(name: "Ana", age: 25, city: "Madrid")

// Bind each field to a local variable
#(name: n, age: a) = person    // n="Ana"  a=25

// Rename fields freely
#(name: who, city: where) = person   // who="Ana"  where="Madrid"
```

The mark is part of the pattern as it is of the literal. A bare
`(name: n, age: a) = person` is refused — *a dictionary pattern is written*
`#(…)` — and `(a, b) = t` takes a tuple apart, by position. The same pattern
goes in a loop head:

```zymbol
filas = [#(k: 1, v: 2), #(k: 3, v: 4)]

@ #(k: a, v: b):filas { >> a "-" b " " }
>> ¶                                   // → 1-2 3-4
```

### Semantics on Existing Variables

Destructuring **overwrites** any variable that already exists in the current scope — it does not shadow and does not produce an error:

```zymbol
a = 99
[a, b] = [10, 20]
>> a ¶    // 10  — a was overwritten
>> b ¶    // 20  — b was created
```

Positions discarded with `_` leave all other existing variables unchanged:

```zymbol
a = 99
b = 88
[a, _, c] = [10, 20, 30]
>> a ¶    // 10  — overwritten
>> b ¶    // 88  — untouched (not in the pattern)
>> c ¶    // 30  — created
```

Inside a function, destructuring operates on the function's isolated local scope — it does not affect outer variables with the same name:

```zymbol
x = 999
f() {
    [x, y] = [1, 2]
    >> x ¶    // 1  — local x
}
f()
>> x ¶        // 999  — outer x unchanged
```

> **Constants are protected**: destructuring into a name declared with `:=` is a
> semantic error (`cannot reassign constant`), the same as direct reassignment.
> Use a different name in the pattern.

All patterns are matched positionally (arrays, positional tuples) or by field name (dictionaries).

---

## 11c. Multi-dimensional Indexing

Zymbol provides a coherent, symbol-first system for navigating nested arrays. Inside a
postfix `[...]`, the `>` character is always a **depth separator**, not a comparison operator.

### Overview

| Syntax | Returns | Description |
|---|---|---|
| `arr[i]` | value | 1-D access (unchanged, 1-based) |
| `arr[i>j]` | value | Scalar deep access — row i, col j |
| `arr[i>j>k]` | value | Depth 3+ — any nesting level |
| `arr[(expr)>j]` | value | Computed index — expression in `()` |
| `arr[-1>-1]` | value | Negative indices — last row, last col |
| `arr[[i>j]]` | `[value]` | Flat extraction — single path wrapped |
| `arr[p ; q ; r]` | `[v, v, v]` | Flat extraction — multiple paths |
| `arr[[g] ; [g]]` | `[[…], […]]` | Structured extraction — array of arrays |
| `arr[[p,q] ; [r,s]]` | `[[…], […]]` | Multiple values per group |
| `arr[i>r1..r2]` | `[v, …]` | Range on last step — expand along final axis |
| `arr[r1..r2>j]` | `[v, …]` | Range on intermediate step — fan-out |

All forms are fully supported by **both** the tree-walker and the register VM (`--vm`).

> **Design note**: using `>` as depth separator inside `[...]` is intentional. Context resolves any ambiguity: `arr[a>b]` (no spaces, plain identifiers) is always navigation; `arr[(a > b)]` is a parenthesized comparison. Alternatives evaluated (`:`, `>>`, `,`) conflicted with other grammar rules or added more visual noise. The current syntax is the most readable form achievable within the wordless constraint.

---

### Scalar Deep Access

`>` navigates one level deeper per separator. All indices are 1-based.

```zymbol
m = [[1,2,3], [4,5,6], [7,8,9]]

>> m[2>3] ¶        // → 6    (row 2, col 3)
>> m[1>1] ¶        // → 1    (row 1, col 1)
>> m[-1>-1] ¶      // → 9    (last row, last col)

// Depth 3
cubo = [[[1,2],[3,4]], [[5,6],[7,8]]]
>> cubo[1>2>1] ¶   // → 3
>> cubo[2>2>2] ¶   // → 8
```

### Computed Indices

Plain identifiers work directly as nav atoms. Expressions with operators require `(expr)`:

```zymbol
m = [[1,2,3,4], [5,6,7,8], [9,10,11,12], [13,14,15,16]]
n = 4
mitad = 2

>> m[n>n] ¶             // → 16  (plain variables, no parens needed)
>> m[(mitad)>(n)] ¶     // → 8   (explicit grouping — equivalent)
>> m[(mitad+1)>n] ¶     // → 12  (expression requires parens)
>> m[3>(mitad*2)] ¶     // → 12  (arithmetic in atom)
```

> **Rule**: `arr[a>b]` where `a` and `b` are identifiers is **navigation** (their values
> are used as depth indices). `arr[(a>b)]` is a 1-D index where `(a>b)` evaluates to Bool
> — which causes a runtime type error, as expected.

### Flat Extraction

Returns a **flat array** of values collected from multiple paths.

```zymbol
m = [[1,2,3], [4,5,6], [7,8,9]]

// Single path wrapped → [value]
>> m[[2>3]] ¶                    // → [6]

// Multiple paths → [v1, v2, v3]
>> m[1>1 ; 2>3 ; 3>2] ¶         // → [1, 6, 8]

// Assign and use
diag = m[1>1 ; 2>2 ; 3>3]
>> diag ¶                        // → [1, 5, 9]
>> (diag$#) ¶                    // → 3
```

### Structured Extraction

Returns an **array of arrays**. Each group `[...]` becomes one sub-array.

```zymbol
m = [[1,2,3], [4,5,6], [7,8,9]]

// Each single path → [[v1], [v2], [v3]]
>> m[[1>1] ; [2>3] ; [3>2]] ¶         // → [[1], [6], [8]]

// Multiple values per group → [[v1, v2], [v3, v4]]
>> m[[1>1, 1>3] ; [3>1, 3>3]] ¶       // → [[1, 3], [7, 9]]

// Corners of the matrix
corners = m[[1>1, 1>3] ; [3>1, 3>3]]
>> corners[1] ¶                        // → [1, 3]
>> corners[2] ¶                        // → [7, 9]
```

### Ranges (`..`) on Navigation Steps

The `..` range can appear on **any** step. Its position determines which dimension expands.

#### Range on the last step — expands columns

```zymbol
m = [[1,2,3], [4,5,6], [7,8,9]]

// Row 1, cols 2 to 3
>> m[[1>2..3]] ¶                  // → [2, 3]

// Two groups with col ranges → sub-matrices
>> m[[1>2..3] ; [2>2..3]] ¶       // → [[2, 3], [5, 6]]

// Reconstruct full matrix
>> m[[1>1..3] ; [2>1..3] ; [3>1..3]] ¶   // → [[1, 2, 3], [4, 5, 6], [7, 8, 9]]
```

#### Range on an intermediate step — fan-out

The range expands that dimension; remaining steps apply to each element in the range.

```zymbol
m = [[1,2,3], [4,5,6], [7,8,9]]

// Rows 1-2 at col 2; rows 2-3 at col 3
>> m[[1..2>2] ; [2..3>3]] ¶    // → [[2, 5], [6, 9]]

// Layer 1, rows 1..3, col 2 (3D cube example)
cubo = [
    [[1,2,3], [4,5,6], [7,8,9]],
    [[10,11,12], [13,14,15], [16,17,18]]
]
>> cubo[1>1..3>2] ¶               // → [2, 5, 8]
```

#### Ranges with variable bounds

Range ends can be any nav atom — literal, identifier, or `(expr)`:

```zymbol
m = [[1,2,3,4], [5,6,7,8], [9,10,11,12], [13,14,15,16]]
inicio = 2
fin = 4
mitad = 2

>> m[1>inicio..fin] ¶             // → [2, 3, 4]
>> m[[1>1..(mitad)] ; [(mitad+1)>1..(mitad)]] ¶   // → [[1, 2], [9, 10]]
```

### Nested Ranges (Double Fan-out)

A single path can carry ranges on multiple steps. Each range emits an inner loop:

```zymbol
cubo = [
    [[1,2,3], [4,5,6], [7,8,9]],
    [[10,11,12], [13,14,15], [16,17,18]]
]

// Layers 1-2, rows 1-2 — four rows total (flat)
>> cubo[1..2>1..2] ¶
// → [[1, 2, 3], [4, 5, 6], [10, 11, 12], [13, 14, 15]]
```

### Refused: chained `arr[i][j]`

The C/Python-style chained index is **not a form of Zymbol**. One bracket group
addresses one element, however deep it lies, and `>` is what goes between the
steps.

```zymbol
m = [[1,2,3], [4,5,6], [7,8,9]]
>> m[2>3] ¶     // → 6
>> m[2][3] ¶    // ✗ chained index does not exist: 'm[…][…]' is not a
                //   form of Zymbol
                //   help: nesting is navigated with '>', so this is 'm[i>j]'
```

**The rule governs how an element is addressed, not what is done with it.** The
chain is refused as soon as it is read, whatever follows the group — so these are
one rule and not five:

```zymbol
>> m[2][3] ¶         // read
x = m[2][3]          // read into a name
m[2][3]$~ 0          // edit
x = m[2][3]$~ 0      // build
m[2][3]$+ 5          // any other `$`
m[2][3] = 0          // (this one keeps the older `indexed assignment` message)
```

It was deprecated in v0.0.4 and refused in v0.0.9. In between it parsed and ran,
and this page said a warning "may be added in a future version" — so the rule
existed in the prose and in no engine, which left the language with two spellings
of one access and nothing to tell them apart. That is the same argument that had
already withdrawn the chained *write* (`m[i][j] = v`, `d["x"]["y"]$~ v`); the read
was the half that had been left.

### Where the line falls

What is refused is **navigating in two hops**: both groups walking down the same
structure, which is what `>` does in one. A bracket after something that is not
itself an access is one group, not a chain, and stays legal:

```zymbol
m = [[1,2,3], [4,5,6], [7,8,9]]
f() { <~ [7,8,9] }

// indexing a literal
>> [1,2,3][2] ¶                        // → 2

// indexing what a call returned
>> f()[2] ¶                            // → 8

// indexing what an extraction built
>> m[[1>1, 1>3] ; [3>1, 3>3]][1] ¶     // → [1, 3]
```

The last one is the interesting one. An extraction does not *descend* into `m` —
it collects values from several paths and **builds a new collection** that was
nowhere in `m`:

```zymbol
m = [[1,2,3], [4,5,6], [7,8,9]]
esquinas = m[[1>1, 1>3] ; [3>1, 3>3]]
>> esquinas ¶                             // → [[1, 3], [7, 9]]  — a new value
>> esquinas[1] ¶                          // → [1, 3]            — one access
```

Indexing that is the same act as indexing `f()`'s result, so it is written the
same way.

### Error Cases

```zymbol
m = [[1,2], [3,4]]

// Index 0 is always invalid in nav paths
!? { >> m[1>0] ¶ } :! { >> "caught: index 0 is invalid" ¶ }

// Out of bounds
!? { >> m[5>1] ¶ } :! { >> "caught: out of bounds" ¶ }
```

---

## 12. Tuples

Tuples are **immutable** ordered containers. Once created, their elements cannot be
modified. They can hold values of different types (unlike arrays, which are homogeneous).
Use tuples to represent fixed records; use arrays for dynamic, same-type collections.

### Positional Tuple

```zymbol
point = (10, 20)
>> point[1] ¶    // → 10
>> point[2] ¶    // → 20

// Tuples allow mixed types
data = (42, "hello", #1, 3.14)
>> data[3] ¶    // → #1
```

### Dictionary — a Tuple with Named Fields

```zymbol
person = #(name: "Alice", age: 25, active: #1)

// Access by field name
>> person.name ¶    // → Alice
>> person.age ¶     // → 25

// Access by key — the bracket reaches ANY key, including a computed one
>> person["name"] ¶ // → Alice
campo = "age"
>> person[campo] ¶  // → 25

// Nested dictionaries
pos = #(x: 10, y: 20)
p = #(pos: pos, label: "origin")
>> p.label ¶        // → origin
>> p.pos.x ¶        // → 10
```

> **A tuple with named fields is a dictionary.** It is mutable, its keys can be
> computed, added and removed, and it can be walked. “Named tuple” stopped being
> a defensible name the moment the thing could change — a tuple is immutable by
> definition. See “Dictionaries”.
>
> **The position is not an address.** `person[1]` is an error — *a dictionary is
> addressed by key, not by position* — because adding a key changes what sits at
> each position. The whole positional family goes with it: `d[-1]`, `d[2]$~ v`,
> `d$-[2]`, `d$[1:2]`. See COLLECTIONS.md.

### Immutability

A **positional** tuple cannot change. Any attempt to modify one in place is an
error, whatever the operator — immutability is a property of the value, not an
exception inside each `$`:

```zymbol
t = (10, 20, 30)
t[1] = 99     // ❌ indexed assignment does not exist
t[1]$~ 99     // ❌ cannot modify tuple 't': tuples are immutable
t$+ 40        // ❌ same error
```

To derive a new tuple, use the same operators with their **result** — the rule of
the result again, and the original is never touched:

```zymbol
t = (10, 20, 30)
t2 = t[2]$~ 999
>> t ¶     // → (10, 20, 30)   ← original unchanged
>> t2 ¶    // → (10, 999, 30)  ← new tuple

t3 = t$+ 40
>> t3 ¶    // → (10, 20, 30, 40)
```

> A tuple with **named** fields is a different thing — a **dictionary** — and it
> *is* mutable. See “Dictionaries” below. The colon is what separates them.

Rebuilding explicitly remains valid when several fields change at once:

```zymbol
person = #(name: "Alice", age: 25)
other  = #(name: person.name, age: 26)
```

> **Constants vs immutability**: `:=` makes the *variable binding* constant (the name
> cannot be rebound at all). Tuples make the *value* immutable (elements cannot change).
> Both mechanisms are independent and complementary.

---

## 12b. Dictionaries

A tuple with **named** fields is a dictionary, and since v0.0.9 it is written
`#(clave: valor)`. `(1, 2)` is a positional tuple and is immutable; `#(a: 1, b: 2)`
is a dictionary and is mutable; `#()` is the empty dictionary, which `()` could
not be, since it would have to be the empty tuple as well.

> **`(a: 1, b: 2)` is now an error** — *a dictionary is written `#(…)`*. The colon
> alone used to be the only thing separating the two, so one bracket shape carried
> two types that behave nothing alike: one immutable and addressed by position, the
> other mutable and addressed by key. The mark says which is meant before the reader
> reaches the colon.

It is addressed **by key, and only by key**. A literal that writes the same key twice is
refused before the program runs (v0.0.11) — `#(a: 1, a: 2)` says *key 'a' appears twice in
the dictionary* — because one of the two values would be lost without a word
(`zymbol-design/COLLECTIONS.md` § 5).

### Reading

```zymbol
u = #(nombre: "Ana", edad: 30)

>> u.nombre ¶          // the dot reaches keys that are identifiers
>> u["nombre"] ¶       // the bracket reaches ANY key

clave = "edad"
>> u[clave] ¶          // ← the key may be COMPUTED
```

The dot is convenient; the bracket is what JSON needs, because a JSON key can be
any string:

```zymbol
u["dos palabras"]$~ 7      // the dot cannot spell this key
>> u["dos palabras"] ¶
```

### An absent key is an error

Reading a key that is not there raises `##Key` — Python's `KeyError`, not
JavaScript's `undefined`. It is coherent with `a[0]`, which is also an error
rather than a silently wrong answer:

```zymbol
>> u["sueldo"] ¶
// Runtime error: no key 'sueldo' in dictionary — available: nombre, edad
```

Which makes `$?` necessary: on a dictionary it asks about the **key**, as `in`
does in Python and in JS.

```zymbol
? u$? "sueldo" {
    >> u["sueldo"] ¶
}
```

### Modifying, adding and removing

```zymbol
u["edad"]$~ 31            // modifies in place (the rule of the result)
otro = u["edad"]$~ 31     // builds; u is untouched

u["ciudad"]$~ "Lima"      // a key that is NOT there gets ADDED
u$-["ciudad"]             // removed by its address, which IS the key
```

> Note the contrast with the array, where `arr[7]$~ v` fails on an absent
> element. The two are not inconsistent: an array is addressed by POSITION, so
> writing past the end would leave a hole; a dictionary is addressed by KEY and
> has none to leave.

### Walking

`@ k:d` yields the **keys**, in insertion order — `for k in d`, as Python spells
it. With `d[k]` available the key is enough to reach the value:

```zymbol
d = #(alfa: 10, beta: 20)
@ clave:d {
    >> clave " = " d[clave] ¶
}
```

And the pattern form asks for both halves at once:

```zymbol
@ (clave, valor):d {
    >> clave " → " valor ¶
}
```

### Nesting — this is already JSON

```zymbol
config = #(
    servidor: #(host: "localhost", puerto: 8080),
    etiquetas: ["web", "api"]
)

>> config.servidor.host ¶
>> config["servidor">"puerto"] ¶   // 8080: one path, not two brackets

// A navigation path reaches down and modifies. A step is an ordinary
// expression, and its VALUE says how to address: an Int is a position, a
// string is a key.
k1 = "servidor"
k2 = "puerto"
>> config[k1>k2] ¶
config[k1>k2]$~ 9090
config["servidor">"puerto"]$~ 9090     // a literal key works the same
```

### The position is not an address

Everything positional is refused on a dictionary, because adding a key changes
what sits at each position and a program that depended on it would stop being
correct with nothing to say so:

```zymbol
d[2]        d[-1]        d[2]$~ v
d$-[2]      d$[1:2]      d$[2..3]      d$-[1:2]
// error: a dictionary is addressed by key, not by position
```

There is no principled line between “the second key” and “the first two keys”,
and a positional *write* is strictly worse than a positional read — it corrupts
data rather than returning the wrong value. This is Python's position: `dict`
has no indexing and no slicing, and the slice gets **no** key-based replacement:
“the first two keys” is not a question a dictionary should answer.

A **positional tuple** keeps the whole family — there the index is the only
address there is, and the size is fixed.

## 13. Strings

### Basic Operations

```zymbol
s = "Hello World"

// Length
n = s$#
>> n ¶    // → 11

// Contains (char or substring)
>> (s$? 'W') ¶         // → #1
>> (s$? "World") ¶     // → #1

// Slice — 1-based inclusive on both ends
sub = s$[1..5]
>> sub ¶    // → Hello

// Slice count-based (alternative syntax)
sub2 = s$[1:5]
>> sub2 ¶    // → Hello  (identical result)

// Split by char or substring — $/ operator
parts = "a,b,c,d" $/ ','
>> parts ¶    // → [a, b, c, d]

parts2 = "one::two::three" $/ "::"
>> parts2 ¶   // → [one, two, three]
```

### Advanced String Operators

```zymbol
s = "hello world"

// $+ — append char or string
s2 = s$+ "!"
>> s2 ¶    // → hello world!

// $+[i] — insert before char position i (1-based)
ins = s$+[6] "!!!"
>> ins ¶    // → hello!!! world

// $- val — remove first occurrence of char or substring
rem1 = s$- 'l'
>> rem1 ¶    // → helo world

// $-- val — remove all occurrences
rem2 = s$-- 'l'
>> rem2 ¶    // → heo word

// $-[i] — remove char at index (1-based)
rem3 = s$-[1]
>> rem3 ¶    // → ello world

// $-[start..end] — remove char range, 1-based inclusive start, inclusive end
rem4 = s$-[1..5]
>> rem4 ¶    // → world

// $-[start:count] — remove char range, count-based (alternative syntax)
rem4b = s$-[1:5]
>> rem4b ¶    // → world  (identical result)

// $?? — find all positions of a pattern (returns 1-based positions)
pos = s$?? "o"
>> pos ¶    // → [5, 8]  (1-based char positions)

// $~~[pattern:replacement] — replace all occurrences
rep = s$~~["l":"L"]
>> rep ¶    // → heLLo worLd

// $~~[pattern:replacement:N] — replace only first N occurrences
rep1 = s$~~["l":"L":1]
>> rep1 ¶   // → heLlo world

// $/ — split by char or substring
parts = "a,b,c,d" $/ ','
>> parts ¶    // → [a, b, c, d]

parts2 = "one::two::three" $/ "::"
>> parts2 ¶   // → [one, two, three]
```

`$??` reports every position where the pattern starts, so matches may overlap:
`"aaaa"$?? "aa"` is `[1, 2, 3]`. A pattern longer than the text is found nowhere (`[]`).

**An empty pattern is refused.** `$??`, `$/` and `$~~` locate occurrences, and there is
no single answer to where the empty string occurs, so all three raise a `##Index` error
for `""`. `s$? ""` is still `#1`, and `$-`/`$--` with `""` remove nothing:

```zymbol
!? {
    parts = "hello" $/ ""
    >> parts ¶
} :! ##Index {
    >> "refused: " _err ¶    // → refused: ##Index($/ delimiter must not be empty)
}
>> ("hello"$? "") ¶          // → #1
```

### Build Strings with `$++`

`$++` builds a string (or array) by appending items to a base. All items must
be on the same line. Non-string values are converted to their string representation:

```zymbol
n = 42
pi = 3.14
flag = #1

// String base — append any number of values
s = "n=" $++ n " pi=" pi " ok=" flag
>> s ¶    // → n=42 pi=3.14 ok=#1

// Equivalent to interpolation, but useful when values are computed
// Note: (expr) closes the juxtaposition chain — use an intermediate variable
label = "result"
tmp = 100 * 2
out = label $++ "=" tmp
>> out ¶    // → result=200

// Array base — append elements
arr = [1, 2, 3] $++ 4 5 6
>> arr ¶    // → [1, 2, 3, 4, 5, 6]
```

### Concatenation — Two Correct Forms

```zymbol
name = "Alice"
n = 42

// 1. Juxtaposition in >> (canonical)
>> "Hello " name " you have " n " items" ¶

// 2. String interpolation (most readable)
desc = "Hello {name}, you have {n} items"
>> desc ¶
```

An item may open with a prefix operator — a cast, a `#…|x|` format, `0x|x|`, `!` —
wherever items are juxtaposed: in an assignment, after `<~` and in `$++` as in `>>`:

```zymbol
f = 3.7
label = "rounded=" ###f " flag=" !#1
>> label ¶    // → rounded=4 flag=#0
```

Juxtaposition also works **inside** call arguments, array elements, tuple
elements and grouped expressions — so a composed string can be handed straight
to a function without an intermediate variable. A comma always separates;
juxtaposition never swallows one:

```zymbol
name = "Alice"
n = 42

label(s) { <~ "[" s "]" }
pair(a, b) { <~ a "/" b }

// call arguments — no intermediate variable needed
>> label("v" n) ¶                // → [v42]
>> label(name " v" n) ¶          // → [Alice v42]
>> label("<" label("v" n) ">") ¶ // → [<[v42]>]

// the comma still separates: two arguments, not one
>> pair("a" 1, "b" 2) ¶          // → a1/b2

// array elements, grouped expressions and tuple elements
lista = [name " one", "two " n]
>> lista[1] ¶                    // → Alice one
grupo = (name " v" n)
>> grupo ¶                       // → Alice v42
```

One difference from statement level: a following `(` never continues the chain
inside these positions, because there a parenthesis is ambiguous with a lambda,
a tuple and a grouped expression. Bind it to a variable first, or reach for
interpolation.

### Iterating Characters

```zymbol
@ c:"hello" { >> c "-" }
>> ¶    // → h-e-l-l-o-
```

### String Repeat — `$*`

`"string" $* N` repeats a string N times and returns the result. N must be a non-negative Int.

```zymbol
cols   = 40
line   = "=" $* 20
sep    = "-" $* 10
border = "|" $* (cols - 2)

>> line ¶    // → ====================
>> sep ¶     // → ----------

// N = 0 → empty string (nothing printed before ¶)
>> ("x" $* 0) ¶

// Useful for padding and TUI borders
titulo = "Score"
>> "[" titulo "]" ¶              // → [Score]
>> "=" $* (titulo$# + 2) ¶      // → =======
```

---

## 14. Higher-Order Functions

HOF operators accept **inline lambdas** or **named function references** directly.

```zymbol
nums = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]

// $> — map
doubled = nums$> (x -> x * 2)
>> doubled ¶    // → [2, 4, 6, 8, 10, 12, 14, 16, 18, 20]

// $| — filter
evens = nums$| (x -> x % 2 == 0)
>> evens ¶    // → [2, 4, 6, 8, 10]

// $< — reduce: (initial, (acc, x) -> expr)
sum = nums$< (0, (acc, x) -> acc + x)
>> sum ¶    // → 55

// Direct chaining — each operator applies to the result of the previous one
chained = nums$| (x -> x > 3)$> (x -> x * x)
>> chained ¶    // → [16, 25, 36, 49, 64, 81, 100]

// Intermediate variables do the same thing and read better in long pipelines
step1 = nums$| (x -> x > 3)
step2 = step1$> (x -> x * x)
>> step2 ¶    // → [16, 25, 36, 49, 64, 81, 100]
```

### Named Functions as First-Class HOF Arguments

Named functions are first-class values and can be passed directly to HOF operators:

```zymbol
double(x) { <~ x * 2 }
is_big(x) { <~ x > 5 }

nums = [1, 2, 3, 4, 5, 6, 7, 8]

// Pass named function directly — no wrapper lambda needed
r = nums$> double
>> r ¶    // → [2, 4, 6, 8, 10, 12, 14, 16]

filtered = nums$| is_big
>> filtered ¶    // → [6, 7, 8]

// Assign to variable and reuse
f = double
>> f(5) ¶        // → 10
>> [1,2,3]$> f ¶  // → [2, 4, 6]  (via intermediate variable)
```

When a named function is used as a value, it captures the current scope (like a lambda).
The captured scope is fixed at the point of assignment, not at the point of call.

### Reduce with Block Lambda

```zymbol
data = [3, 1, 4, 1, 5, 9, 2, 6]
maximum = data$< (data[1], (max, x) -> {
    ? x > max { <~ x }
    <~ max
})
>> maximum ¶    // → 9
```

---

## 15. Pipe Operator

Pipes a value into a function. When the function takes the piped value as its **only** argument, `_` is optional — `x |> f` is equivalent to `x |> f(_)`:

```zymbol
double = x -> x * 2
add = (a, b) -> a + b
inc = x -> x + 1

// Implicit first-position: x |> f  ≡  f(x)
r1 = 5 |> double
>> r1 ¶    // → 10

r2 = 5 |> (x -> x * 3)
>> r2 ¶    // → 15

// Explicit placeholder required when pipe value is NOT in first position
r3 = 10 |> add(_, 5)
>> r3 ¶    // → 15

r4 = 5 |> add(2, _)
>> r4 ¶    // → 7

// Chained pipe — implicit and explicit can be mixed
r5 = 5 |> double |> inc |> double
>> r5 ¶    // → 22  (5→10→11→22)

r5b = 5 |> double(_) |> inc(_) |> double(_)
>> r5b ¶   // → 22  (equivalent)

// Pipe with closure
factor = 3
r6 = 7 |> (x -> x * factor)
>> r6 ¶    // → 21
```

---

## 16. Error Handling

### Try / Catch / Finally

```zymbol
!? {
    x = 10 / 0
    >> "never reaches here" ¶
} :! ##Div {
    >> "division by zero caught" ¶
} :! ##IO {
    >> "IO error" ¶
} :! {
    >> "other error: " _err ¶    // _err holds the error message
} :> {
    >> "always runs (finally)" ¶
}
```

### Error Types for `:! ##Type`

| Type | When |
|------|------|
| `##Div` | Division by zero |
| `##Index` | Index out of bounds |
| `##Key` | Key not in a dictionary |
| `##Range` | Outside the integer range — or a code that is no character, given to `0d\|n\|` or read by `0x\|…\|` |
| `##Type` | Type mismatch |
| `##Parse` | Data parsing failure — also a text read as a number that it is not: compared with one (`"a" < 10`), rounded, truncated or converted by base |
| `##IO` | File / system operations |
| `##Network` | Network errors |
| `##DB` | Database errors (`std/db`) |
| `##Time` | A date that does not exist, an unknown zone or unit (`std/time`) |
| `##Depth` | More than 10 000 calls active at once (v0.0.11) — a tail call does not count |
| `##Memory` | The system would be left with less than its reserve of memory, or the program past its limit (v0.0.12) |
| `##_` | Generic catch-all |

`##Div` to `##Type` come from the operation that fails. `##Parse` to `##Time` are
also the kinds of the soft error values the standard modules return, tested with
`$!`. `##Depth` comes from the call that would go one past the limit. `##Memory` comes from
the growth that would leave the system without its reserve — a `$*` whose size is known is
refused before anything is built — or from the next call or turn of a loop after it
([§1](#1-running-programs)). These are the thirteen kinds an engine produces; the parser accepts any name
after `##`, and a name that is not one of them simply never matches.

```zymbol
// Typed catch example
!? {
    arr = [1, 2, 3]
    v = arr[10]
} :! ##Index {
    >> "index out of bounds" ¶
} :! {
    >> "other: " _err ¶
}
// → index out of bounds
```

### `##Kind("message")` — Build an Error Value

A program builds the same soft error the standard modules return: the kind, written
as `:!` writes it, and the message in parentheses.

```zymbol
leer_regla(t) {
    ? t$# == 0 { <~ ##Parse("regla vacía") }
    <~ t
}
r = leer_regla("")
>> r ¶          // → ##Parse(regla vacía)
>> r$! ¶        // → #1
>> r#? ¶        // → (##Parse, 11, ##Parse(regla vacía))
```

- **It is a value, not a raise.** `$!` sees it and `$!!` propagates it; a `:!`
  does not, because nothing was thrown — the same as a soft error from `std/io`.
- **The kind is any name**, as it is after `:!`: `##Parse`, `##IO`, or a kind of
  the program's own, in any script (`##Regla`, `##Κανόνας`).
- **The message is a String**, and it is a delimited position like a call
  argument, so it juxtaposes: `##Parse("line " n)`. A message the analyser knows
  is not text is refused before running; one it cannot know raises `##Type`.
- **Written together**: `##Parse ("x")` and `## Parse("x")` are refused, and
  `##Parse` alone stands only after `:!`.
- **Read it back with a pattern**: `?? r { ##Parse(msg) => … }` puts the message in
  `msg` (§ 7, Error Patterns).

### `$!` — Check if Value is an Error

```zymbol
x = 42
is_err = x$!
>> is_err ¶    // → #0 (not an error)
```

### `$!!` — Propagate Error to Caller

If the value is an error, `$!!` returns it **early** to the caller (the rest of the
body never runs); if it is not an error, execution continues. Works identically in
named functions and lambdas, in both engines:

```zymbol
process(value) {
    ? value < 0 {
        value$!!    // propagates error up to caller
    }
    <~ value * 2
}

// Same semantics inside a lambda:
handler = (x -> { x$!! <~ "ok" })   // error in → error out; otherwise "ok"
```

Outside any function the caller is the operating system: a `$!!` on an error ends
the program, **saying which error ended it**, as any runtime error does —

```
Runtime error: ##IO(No such file or directory (os error 2))
  --> main.zy:4
```

— and the exit status is 1. That holds inside a top-level `!?` too: nothing was
thrown, so no `:!` sees it.

### Nested Try Blocks

```zymbol
!? {
    !? {
        x = 10 / 0
    } :! ##Div {
        >> "inner: div zero" ¶
    }
    >> "continues after inner try" ¶
} :! {
    >> "outer error" ¶
}
// → inner: div zero
// → continues after inner try
```

### Exception Flow vs Value Flow

Zymbol has two distinct error-handling mechanisms. Choose based on how the error should travel.

#### Exception flow — `!?` / `:!` / `:>`

Errors propagate **as exceptions** through the call stack. `!?` intercepts them at a boundary.

```zymbol
safe_get(arr, idx) {
    !? {
        <~ arr[idx]    // throws ##Index if out of bounds
    } :! {
        <~ -1          // convert exception to sentinel value
    }
}

>> safe_get([10, 20], 2) ¶    // → 20
>> safe_get([10, 20], 99) ¶   // → -1
```

**Use when**: catching errors at a boundary, performing cleanup (`:>`), or returning a sentinel on failure.

#### Value flow — `$!` / `$!!`

Errors travel as **ordinary return values**. The caller receives them and decides what to do.

```zymbol
risky(arr, idx) {
    !? {
        <~ arr[idx]
    } :! {
        <~ _err        // return the error as a value (not an exception)
    }
}

process(arr, idx) {
    result = risky(arr, idx)
    ? result$! { result$!! }   // early-return the error to our own caller
    <~ result * 10
}

r = process([5, 10, 15], 2)
>> r$! ¶    // → #0 (not an error)
>> r ¶      // → 100

r2 = process([5, 10, 15], 99)
>> r2$! ¶   // → #1 (is an error)
>> r2 ¶     // → ##Index(array index out of bounds: index 99 for array of length 3)
```

`$!!` is an **early return** — it causes the function to return the error value to its caller. It does **not** throw an exception, so it cannot be caught with `!?/:!`.

**Use when**: chaining multiple operations where any step can fail, or building pipelines that defer error handling to the top level.

#### Decision guide

| Situation | Use |
|-----------|-----|
| Intercept a runtime error at a boundary | `!? / :!` |
| Always run cleanup regardless of outcome | `!? / :>` |
| Return a safe default on failure | `!? / :! { <~ default }` |
| Pass an error up through a call chain | `<~ _err` then `$!! ` |
| Check if a return value is an error | `val$!` |
| Re-propagate an error value early | `val$!!` |

---

## 17. Modules

### Module File Structure

A module file contains exactly one closed block: `# name { ... }`. Everything inside the braces is the module body. Nothing is allowed before `#` or after the closing `}`.

```zymbol
// file: lib/utils.zy
# utils {
    <# ./dep => d          // imports (must precede re-exports that reference the alias)

    #> {                   // export block
        add
        PI                 // constant — accessible as alias.PI
        get_count          // getter for private mutable state
        set_count
    }

    PI    := 3.14159       // exported constant — immutable
    count = 0              // private mutable state — persists across calls

    add(a, b) { <~ a + b }

    get_count() { <~ count }
    set_count(n) { count = n }

    private_fn(x) { <~ x * 2 }    // not in #> — inaccessible from outside
}
```

**Recommended ordering inside the block**: `<#` imports → `#>` export block → constants/variables → function definitions. The parser accepts any ordering, but `<#` aliases used in `#>` re-exports must appear before the `#>` block.

> ⚠ **A module declares what it exports.** Leaving `#>` out is an error, in every engine:
>
> ```
> error: E014: module 'm' does not declare what it exports
>   = help: add '#> { … }' inside the module block, naming what it exports — an empty
>           '#> { }' says it exports nothing
> ```
>
> **`#> { }` is how a module says it exports nothing** — it loads, holds its state, and keeps
> every name private. That is a module with no public surface, not a module with no rule.
>
> Until 2026-09-04 the omission was undefined and the three engines filled the silence three
> ways: the tree-walker exported everything, the register VM and the browser engine exported
> nothing, and `zymbol check` reported neither. See REFERENCE.md L48.
>
> The block goes **inside** `# name { … }`. A `#>` at file top level is refused by all three
> engines: *an export block belongs inside a module block*.

### Allowed and Forbidden Inside a Module Body

| Element | Allowed | Notes |
|---------|---------|-------|
| `<# path => alias` | ✓ | Import |
| `#> { ... }` | ✓ | Export block |
| `NAME := literal` | ✓ | Exported constant (literal RHS only, collections included) |
| `var = literal` | ✓ | Private mutable state (literal RHS only, collections included) |
| `fn(params) { }` | ✓ | Function definition |
| `>> expr` | ✗ | **E013** — output not allowed in module body |
| `<< var` | ✗ | **E013** — input not allowed in module body |
| `fn_call()` standalone | ✗ | **E013** — call not allowed at module top-level |
| `x = fn_call()` | ✗ | **E013** — non-literal initializer |
| `? / @ / ?? / !?` | ✗ | **E013** — control flow not allowed in module body |
| `! "shell"` | ✗ | **E013** — shell exec not allowed in module body |
| `<~ expr` | ✗ | **E013** — return not allowed outside function |

**E013** is raised whenever an executable statement appears at the module top-level. Function bodies are unrestricted — the limitation only applies to the module block itself.

**A literal includes a collection literal**, recursively: `[1, 2, 3]`, `(1, 2)`,
`#(a: 1, b: 2)` and a dictionary of dictionaries all name a value rather than
computing one, and all initialise module state. What stays out is anything that
computes — a call, a name, an operator, an interpolated string — at any depth.

```zymbol
# catalogo {
    #> { texto }
    IDIOMAS := ["es", "en"]                    // ✓ exported constant
    tabla = #(es: "hola", en: "hi")             // ✓ private state
    // tabla = json::decode(io::read("x"))     // ✗ E013 — a call computes
    texto(k) { c = k
        ? (tabla$? c) { <~ tabla[c] }
        <~ c }
}
```

Until v0.0.9 only a scalar was accepted here, which is why four of the project's
applications wrote their translation tables as `??` chains inside a function: it
was the only way to put a table in a module.

> Since v0.0.8, importing a module also runs the full **semantic analysis** on
> it (both engines): reassigning a module constant or violating scope rules
> inside a module function fails at import time with a semantic error. Module
> constants are additionally protected at runtime — reassignment from a module
> function is a runtime error even if static analysis was bypassed.

### Visibility Model

| Declaration | Exported in `#>` | External access | Persists across calls |
|-------------|------------------|-----------------|-----------------------|
| `PI := 3.14` | yes | `alias.PI` (read-only) | yes (immutable) |
| `count = 0` | no (excluded even if listed) | ✗ error | **yes — write-back** |
| `fn()` | yes | `alias::fn()` | — |
| `private_fn()` | no | ✗ error | — |

**Module state identity is per file path**: importing the same module file
several times — even under different aliases, even from different importers
(diamond dependencies) — shares **one** state in both engines. Two aliases to
`./counter` increment the same counter.

Since v0.0.8, mutations made by **intra-module calls** persist too: an exported
function may delegate state changes to a private helper, and the calling frame
observes the helper's mutation immediately after the call.

**Private mutable state** (`=` variables) persists between calls and is only reachable through exported getter/setter functions:

```zymbol
// counter.zy
# counter {
    #> { increment, get_value }

    count = 0

    increment() { count = count + 1 }
    get_value() { <~ count }
}
```

```zymbol
// main.zy
<# ./counter => c

c::increment()         // count → 1
c::increment()         // count → 2
n = c::get_value()     // n = 2
>> n ¶

x = c.count            // ✗ Runtime error: Module 'c' has no constant 'count'
```

### Importing and Using

```zymbol
// Import with alias (alias is required)
<# ./lib/utils => u

// Call exported function
result = u::add(5, 3)
>> result ¶    // → 8

// Access exported constant
pi = u.PI
>> pi ¶        // → 3.14159
```

### Import Paths

```zymbol
<# ./module => m         // same directory
<# ../shared/lib => s    // parent directory
<# ./sub/folder => c     // subdirectory
```

### Imports come first

In an executable file, every `<#` precedes the first statement. Blank lines and comments may
sit above them; a statement closes the import section.

```zymbol
<# std/json => js        // ✅ imports first
>> "ready" ¶
```

An import written after a statement is `error: imports must come before any statement`, in
every engine. (Before v0.0.9 the browser engine ran such a file anyway, so a program written
in the playground could fail to parse outside it — see REFERENCE.md L40.)

### An import nobody uses

An alias the file never names again — not as `alias::fn`, not as `alias.CONST`, not in a
re-export — is a warning in every engine, on `run` and on `check`. The program still runs.

```text
<# ./calc => c
<# ./calc => sobra
>> c::add(1, 2) ¶
warning: import 'sobra' is never used
help: remove the import, or call into it as sobra::name or sobra.NAME
```

There is no way to silence it: a variable is sometimes assigned only to be discarded, an
import never is. Delete the line. (Added in v0.0.10: in the GO game a frozen engine was
imported, offered on the menu and never called, and nothing said so.)

### Export Aliases

```zymbol
// Export with a different public name
#> {
    internal_fn => public_name
    INTERNAL_CONST => PUBLIC_CONST
}
```

### Re-export from Another Module

Use `::` to re-export a function imported from another module, and `.` to re-export a constant. Place the `<#` import before `#>` so the alias is in scope. The new public name follows `=>`:

```zymbol
// math.zy
# math {
    <# ./core => c

    #> {
        c::add           // re-export function as-is (callers use m::add)
        c::add => sum    // re-export function with different public name
        c.PI             // re-export constant
        c.PI => TAU      // re-export constant with different name
    }
}
```

> **Note**: Re-export of constants via `.` works in both engines. The old L3 limitation
> (`alias.CONST` failing analysis) was fixed — see REFERENCE.md.

### Subdirectory Module Convention

```zymbol
# .subfolder_file {    // dot prefix for modules inside subfolders
    #> { ... }
    // ...
}
```

### Standard Library Modules (`std/*`)

Zymbol ships native modules written in Rust, consumed through the **same** module system —
import a `std/<name>` path with an alias, then call `alias::func(...)`. No filesystem lookup,
no new syntax. They work in both engines (tree-walker and `--vm`).

```zymbol
<# std/math => m
<# std/json => j

>> m::sqrt(2.0) ¶              // → 1.4142135623730951
>> m.PI ¶                      // → 3.141592653589793 (exported constant)
datos = j::decode("[1,2,3]")  // JSON text → Array
>> datos ¶                    // → [1, 2, 3]
```

Because native functions live in the same table as user functions, they re-export through
the i18n pattern with no special handling:

```zymbol
# json_es {
    <# std/json => _j
    #> {
        _j::decode => decodificar
        _j::encode => codificar
    }
}
```

| Module | Functions | Since |
|--------|-----------|-------|
| `std/math` | `sqrt` `exp` `ln` `log` `pow` `abs` `ceil` `floor` `round` `min` `max` `sin` `cos` `tan` `asin` `acos` `atan` `atan2` `sinh` `cosh` `tanh` `sigmoid` · constants `PI`, `E` | v0.0.6 |
| `std/random` | `entero` `rango` `peso_f64` · `semilla` (v0.0.11) | v0.0.6 |
| `std/json` | `decode(text)` `decode_map(text, map)` `encode(value)` | v0.0.7 |
| `std/io` | `read` `write` `append` `exists` `delete` `list` `mkdir` · `read_bytes` `write_bytes` `read_lines` `read_bytes_at` (v0.0.12) | v0.0.7 |
| `std/net` | `get` `post` `post_json` `head` · `timeout` (v0.0.11) · `request` `request_bytes` (v0.0.13) | v0.0.7 |
| `std/db` | `connect` `disconnect` `exec` `query` `query_one` `query_value` `tx` `begin` `commit` `rollback` `savepoint` `release` `rollback_to` `exec_script` `table_exists` | v0.0.7 |
| `std/term` | `width` `pad_left` `pad_right` `center` `truncate` | v0.0.8 |
| `std/time` | `now` `today` `parts` `of` `format` `add` `diff` | v0.0.9 |
| `std/text` | `upper` `lower` `fold` `graphemes` `utf8` `from_utf8` | v0.0.12 |
| `std/bits` | `and` `or` `xor` `shl` `shr` `not` · `to_le` `to_be` `from_le` `from_be` `signed` | v0.0.12 |
| `std/mem` | `available` `reserve` `used` `total` | v0.0.12 |
| `std/proc` | `start` `write` `read` `read_err` `close_input` `wait` `stop` | v0.0.13 |
| `std/web` | `listen` `next` `reply` `reply_json` `reply_bytes` `body_bytes` `close` | v0.0.13 |

**`std/random` — a seed repeats a run.** `entero(lo, hi)` is an Int in `[lo, hi]`,
`rango(n)` one in `[0, n)`, `peso_f64()` a Float in `[-0.1, 0.1]`. Unseeded, a run draws a
different sequence each time. `semilla(n)` fixes it from that point: the same seed gives the
same numbers on every run **and in every engine** — the tree-walker, the VM and the
playground (v0.0.11). To replay a run, print the seed it used and pass it back as an
argument. The seed belongs to the process, as the numeral mode does: a module that calls
`semilla` fixes the sequence of whoever imports it too.

```zymbol
<# std/random => azar
azar::semilla(2026)
>> azar::entero(1, 6) " " azar::entero(1, 6) " " azar::entero(1, 6) ¶   // → 4 2 2
azar::semilla(2026)
>> azar::entero(1, 6) " " azar::entero(1, 6) " " azar::entero(1, 6) ¶   // → 4 2 2
```

**`std/term` — display width in terminal columns.** `width` counts **columns**, not
graphemes: CJK ideographs, kana, hangul and most emoji take two columns each, so a
framed panel drifts if you lay it out with `$#`. `width` accepts a String or a single
`Char`; `pad_left`/`pad_right`/`center` pad with spaces to an exact column count (an
already-wide string is returned untouched, and `center` gives a spare column to the
right); `truncate` cuts to at most N columns without splitting a wide glyph.

```zymbol
<# std/term => t
>> t::width("手番") ¶                  // → 4  (two columns each), while "手番"$# is 2
>> "[" t::pad_right("go", 6) "]" ¶     // → [go    ]
>> "[" t::center("go", 6) "]" ¶        // → [  go  ]
>> "[" t::truncate("形勢判断", 4) "]" ¶ // → [形勢]  (never half a glyph)
```

This is a **screen** metric. Operating on a string's *content* — split, slice, replace,
repeat — stays in the language's symbols (`$/`, `$[..]`, `$~~`, `$*`); `std/term` never
duplicates them.

**`std/text` — upper case, lower case and case folding.** Case needs Unicode's tables, the
way `width` needs its width tables, so it is a module and not a mark. The rules are
Unicode's with no locale: a program answers the same on every machine, and in every engine,
the playground's included.

- `upper(s)` and `lower(s)` are the full mappings. They take a String or a Char and give a
  String, whose length may change: `ß` upper-cases to `SS`. `lower` turns a capital sigma
  into `ς` at the end of a word and into `σ` elsewhere.
- `fold(s)` is for comparing, and keeps the length. Each code point becomes its simple
  case folding, one code point for one, so a match found in the folded text is at the same
  position in the original. It gives back a String for a String and a Char for a Char. `ß`
  stays `ß` and so does not match `ss`.

```zymbol
<# std/text => tx
>> tx::upper("straße") ¶                           // → STRASSE
>> tx::lower("ТЕТРИС ΣΑΣ") ¶                        // → тетрис σας
>> (tx::fold("Árbol") == tx::fold("áRBOL")) ¶       // → #1
t = "Buscar en GRANDES textos"
i = tx::fold(t) $?? tx::fold("grandes")
>> i ¶                                             // → [11]
```

Anything that is not a String or a Char is a `##Type`. There is no title case and no
locale-specific rule, such as the Turkish dotted `İ`: `upper("i")` is always `I`.

**`graphemes(s)` — what a reader takes for one letter.** A `Char` is one code point, so
`$#` counts code points: `é` written as `e` + U+0301 is 2, a flag is 2, a family joined by
U+200D is 5. `graphemes` cuts a text into its extended grapheme clusters (Unicode's UAX
#29) and gives them as an Array of Strings, one cluster each. Counting them is `$#` of the
array, the third is `[3]`, and an editor moves and deletes over its elements.

```zymbol
<# std/text => tx
bandera = "" |127466| |127480|                      // 🇪🇸, two code points
texto = "a" bandera "b"
g = tx::graphemes(texto)
>> texto$# " " g$# ¶                               // → 4 3
>> g[2] ¶                                          // → 🇪🇸
```

A Char gives an array of one. The clusters follow the same Unicode version as `std/term`'s
`width` and `truncate`, so a cut and a measurement agree.

**`utf8(s)` and `from_utf8(b)` — a text and its bytes, in memory.** `utf8` gives the bytes
UTF-8 writes a String or a Char with, the same ones `io::write` would put in a file: a String
of Chars from `0x00` to `0xFF`, one per byte, the form `io::read_bytes` gives. `from_utf8`
reads such bytes back into the text they encode.

```zymbol
<# std/text => tx
b = tx::utf8("こ🌕")
>> b$# ¶                                           // → 7
@ c:b { >> 0x|c| " " }                             // → 0xE3 0x81 0x93 0xF0 0x9F 0x8C 0x95
>> ¶
>> tx::from_utf8(b) ¶                              // → こ🌕
```

Bytes that are not UTF-8 come from outside the program, so `from_utf8` gives them back as a
soft `##IO`, as `io::read` does for the same file, and counts how many were UTF-8 before the
first that is not: `##IO(text::from_utf8: not UTF-8 after 2 valid bytes)`. Tested with `$!`,
that is the whole of a Latin-1 fallback, because a byte is already the character of its own
code:

```zymbol
<# std/text => tx
leer(b) {
    t = tx::from_utf8(b)
    ? t$! { <~ b }                                 // not UTF-8: Latin-1, as it is
    <~ t
}
>> leer("caf" |0xE9|) " " leer(tx::utf8("café")) ¶   // → café café
```

A Char past `0xFF` in what `from_utf8` is given is no byte, a `##Range`; anything that is not
a String or a Char is a `##Type`. Since v0.0.12 (C-2 of `zymbol-design/CHARACTERS.md`):
before, the only way from a text to its bytes was to write it to a file and read it back.

> Since v0.0.12 (D-18). Before that, a program converted case by adding 32 to code
> points one script at a time (GAP-ZYE-010 in `ZyEdit/HALLAZGOS.md`, GAP-TET-005 in
> `ZyTetris/HALLAZGOS.md`).

**`std/bits` — the bits of an integer, and words of several bytes.** An integer of Zymbol
has no width: it goes from −(2⁶³ − 1) to 2⁶³ − 1, and an overflow is an error, not a wrap.
So the bits are those of a **non-negative** integer, up to 2⁶³ − 1, and the two operations
that need a width take one. A Char is its code, as `#|c|` reads it, so the byte literals
go in as they are written.

- `and(a, b)`, `or(a, b)`, `xor(a, b)` work bit by bit.
- `shl(n, k)` and `shr(n, k)` shift by `k` places, `k` from 0. A `shl` past the range is
  an overflow, as `*` past it is; a `shr` runs out to 0.
- `not(n, w)` inverts the `w` low bits, `w` from 1 to 63: `not(0x0F, 8)` is 240.
- `to_le(n, k)` and `to_be(n, k)` write `n` in `k` bytes, little or big end first: a
  String of `k` Chars from `0x00` to `0xFF`, the form a buffer takes. `k` goes from 1 to 8.
- `from_le(s)` and `from_be(s)` read the number those 1 to 8 bytes write.
- `signed(n, w)` reads a `w`-bit word in two's complement: `signed(0xFF, 8)` is −1.

```zymbol
<# std/bits => b
>> b::and(0xA5, 0x0F) " " b::or(0xA0, 0x05) " " b::xor(0xFF, 0x0F) ¶   // → 5 165 240
>> b::shl(1, 4) " " b::shr(0xF0, 4) " " b::not(0x0F, 8) ¶              // → 16 15 240
w = b::to_le(4660, 2)
>> 0x|w[1]| " " 0x|w[2]| " " b::from_le(w) ¶                          // → 0x34 0x12 4660
>> b::signed(0xFF, 8) " " b::signed(0x7F, 8) ¶                        // → -1 127
```

A negative operand, a width or a size outside its range, a number that does not fit, and
a Char past `0xFF` in a word are `##Range`; an argument of the wrong type is a `##Type`.
Eight bytes is the widest word. Read, one with its first bit set names a number past the
range, and is a `##Range`.

> Since v0.0.12 (D-28; `zymbol-design/BYTES.md`, B-4 and B-5); words of 7 and 8 bytes and
> widths from 54 to 63 since v0.0.13 (D-17). Before v0.0.12, bits were
> arithmetic — `n /! 2 ^ k % 2` — and `and` was a loop over eight of them.

**`std/mem` — the memory a program has.** Four numbers, in bytes, read at the moment they
are asked for — the ones the engine stops a program by ([§1](#1-running-programs)):

- `available()` — what the system can still give this program: the RAM, the swap on disk if
  the configuration counts it (if not, less what the system is paying with it), never more
  than a container's limit or the program's own.
- `reserve()` — what the system is never to be left without.
- `used()` — what this program occupies, as the system sees it.
- `total()` — the memory there is, never more than a limit set on the program.

```zymbol
<# std/mem => m
>> (m::used() > 0) " " (m::available() <= m::total()) ¶   // → #1 #1
```

With them a program decides what to do before it is stopped, and after: wait, give
something back, end something else.

```text
!? {
    resultado = procesar(datos)
} :! ##Memory {
    >> "quedan " m::available() " bytes; la reserva es " m::reserve() ¶
    <\ "pkill -f cache_temporal" \>
    @~ 5000                                  // the next reading sees what was freed
}
```

Reading `std/mem` is the effect `mem` (`zymbol check --effects`, `--deny mem`). In the
browser a page cannot read the system's memory, and each function is a soft `##IO`; a text
or a collection longer than the browser's engine allows is a `##Memory` there.

> Since v0.0.12 (D-35; `zymbol-design/MEMORY_LIMITS.md` M-5).

**`std/proc` — another program, talked to while it runs.** `<\ cmd \>` runs a command to its
end and gives its whole output. `std/proc` starts a program and leaves it running: the
program writes to its input and reads what it says when it says it. A process is a **name**
the program chooses, as a connection is in `std/db`.

- `start(name, cmd, args)` runs `cmd` with those arguments, an Array of String. No shell
  reads them: each one arrives whole, spaces and `$` included.
- `write(name, bytes)` writes to its input. It never waits: what the process has not read
  yet is kept for it.
- `read(name, ms)` gives what it has written to its output since the last read, and waits at
  most `ms` milliseconds for something to come: `""` says nothing came. `0` only looks.
- `read_err(name, ms)` is the same for its error output.
- `close_input(name)` says there is no more input, which is what ends a `cat` or a `sort`.
- `wait(name, ms)` gives its exit status, or `##_` while it runs. One ended by a signal
  gives 128 and the number of the signal, as a shell does; Windows has no signals.
- `stop(name)` ends it, with whatever it started, and the name is free again. A process that
  ended by itself keeps its name, and what it left to read, until `stop`.

```zymbol
<# std/proc => p
<# std/text => tx

p::start("orden", "sort", ["-n"])
p::write("orden", "10\n9\n100\n")
p::close_input("orden")                    // sort answers when its input ends
>> "status " p::wait("orden", 5000) ¶      // → status 0
>> p::read("orden", 5000) $/ '\n' ¶        // → [9, 10, 100, ]
p::stop("orden")
```

What is written and read are **bytes**, a String of Chars from `0x00` to `0xFF`, and a read
can stop in the middle of a character: join the reads until the message is whole, then
`tx::from_utf8`. A text with anything past ASCII is written with `tx::utf8`.

```text
respuesta = ""
@ (respuesta == "" || respuesta[-1] <> '\n') {
    parte = p::read("srv", 200)
    ? parte$! { @! }                       // it closed its output: no more will come
    respuesta = respuesta parte
}
```

What fails outside the program is a soft `##IO`: a command that cannot be started, a name no
process has or one that is taken, a write to a process that ended, a read when the output is
closed and nothing is left. A negative wait and a Char past `0xFF` are `##Range`, a wrong
type is a `##Type`.

Every process ends with the program, however the program ends: its last line, an error,
`--timeout`, Ctrl+C. Only a program killed from outside with no chance to act (`kill -9`)
leaves them, and on Windows not even that one. Starting one is the effect `shell`, as `<\ \>` is: `--deny shell` refuses the
program before it runs. A browser cannot start a program, and the playground refuses the
module.

> Since v0.0.13 (D-32 of v0.0.12; `zymbol-design/PROCESSES.md`). The process has pipes and no
> terminal: a program that draws on the whole screen needs the second phase.

**`std/web` — a web service.** The program listens, asks for the next request with a limit
of time, and answers it. There is no table of routes with functions in it: a request is a
value, and what to do with it is written with `?` and `??`.

```text
<# std/web => w

port = w::listen("api", "127.0.0.1", 8080)
? port$! { >> "no se puede escuchar: " port ¶ }

@ {
    r = w::next("api", 1000)
    ? r == ##_ { @> }                    // nobody asked in this second
    partes = r.path $/ '/'
    ? r.method == "GET" && partes$# == 3 && partes[2] == "clientes" {
        w::reply("api", r, 200, ("cliente " partes[3]))
    } _ {
        w::reply_json("api", r, 404, "\{\"error\": \"no existe\"\}")
    }
}
```

- `listen(name, address, port)` gives the port. `0` asks the system for a free one.
  `"127.0.0.1"` answers this machine alone, and `"0.0.0.0"`, everybody.
- `next(name, ms)` gives the next request, or `##_` when none came in `ms` milliseconds.
- `reply(name, r, status, text[, headers])` answers it with a text; `reply_json` says it is
  JSON, and `reply_bytes` sends bytes. The headers are an Array of `(String, String)`, as in
  `std/net`; the server writes the date and the length.
- `body_bytes(name, r)` gives the body as it came, until the request is answered.
- `close(name)` stops listening and frees the name. The end of the program does it too: what
  was answered finishes going out, and who was waiting gets a 503.

A request is a dictionary:

| Field | What it is |
|---|---|
| `method` | `"GET"`, `"POST"`… |
| `path` | the path, decoded: `/caf%C3%A9` is `/café` |
| `query` | a dictionary of what follows `?`; of a name written twice, the last one |
| `headers` | a dictionary, its names in lower case |
| `body` | the body as text; a soft `##IO` in its place when it is not UTF-8 |
| `target` | what was asked for as it came, undecoded |
| `client` | the address that asked; behind a proxy, the proxy's |
| `id` | the number `reply` finds it by |

**Every request taken has to be answered**, or its client waits. Requests are taken one at a
time, so what one takes is what the others wait.

**What is not a request never reaches the program.** The server answers by itself what is
not HTTP or says two things at once (400), a body of more than 16 MiB (413) or that does
not fit in memory (503), headers of more than 16 KiB (431), one that does not finish coming
(408) and, with 100,000 connections open or as many as the system lets the process have, the next one (503).

**On a small board, keep the program off the CPU that serves the network.** Some boards give
every interrupt of the network to one CPU: `/proc/interrupts` tells which. The program is one
thread, and when Linux puts it on that same CPU each holds up the other. On a Raspberry Pi 4
it is CPU 0, and `taskset -c 1-3 zymbol run service.zy` took a small service, with 64
connections asking at once, from 39,000 requests a second to 120,000 (2026-12-28). It is for
whoever runs the machine to say, so Zymbol does not choose a CPU by itself.

> **What comes in is somebody else's.** `path` may be `/../../etc/passwd`: a program that
> opens files by the path it is given has to look at it first. And what goes into a
> `std/db` statement goes as a parameter, never joined to it.

It cannot listen, no server has that name, the request was answered: a soft `##Network`. A
port or a status out of range and a header with a line break in it are `##Range`. It is the
effect `net`: `--deny net` refuses the program. There is no HTTPS: a service on the open
network goes behind a proxy that has it (Caddy, nginx). A browser cannot listen, and the
playground refuses the module.

> Since v0.0.13 (D-04; `zymbol-design/WEB_SERVICES.md`).

**`std/time` — the clock and the civil calendar.** Before v0.0.9 the only way to learn the
date was to leave the language, `<\ "date +%F" \>`, which is absent on Windows, absent in a
browser, needs `#09#` forced first — otherwise the shell's answer comes back in whatever
script the numeral mode selected and stops being ISO 8601 — and answers nothing beyond
"what day is it": *the last thirty days* cannot be asked of a string.

An **instant** is milliseconds since 1970-01-01T00:00:00Z, always UTC, and that is what
every function passes around. A **date** is a *reading* of an instant, and there is no
reading without saying where the reader is standing, so every function takes an optional
trailing zone — `"UTC"` (the default), `"local"`, or a fixed offset written `"+1000"` /
`"-0400"`.

```zymbol
<# std/time => t

fijo = t::of(2026, 8, 23, 14, 5, 9)     // year, month, day [, hour, minute, second]
>> t::format(fijo, "%F %T") ¶           // → 2026-08-23 14:05:09
>> t::format(fijo, "%F %T", "-0400") ¶  // → 2026-08-23 10:05:09
>> t::format(fijo, "%F", "+1000") ¶     // → 2026-08-24
>> t::parts(fijo).weekday ¶             // → 7
```

`parts` returns a dictionary — `year month day hour minute second millisecond weekday
offset` — with `weekday` numbered as ISO 8601 does it, 1 for Monday. `now()` is the current
instant and `today()` the current date as `YYYY-MM-DD`.

**Below a day it is duration; from a day up it is calendar.** A minute is always 60 000
milliseconds, and a *day* is not always 86 400 000 — a zone that observes daylight saving
has one 23-hour day and one 25-hour day every year. "Tomorrow at the same time" and "24
hours from now" are different questions, and `add`/`diff` answer the first:

```zymbol
<# std/time => t
fijo = t::of(2026, 8, 23, 14, 5, 9)

>> t::format(t::add(fijo, 90, "minute"), "%T") ¶            // → 15:35:09
>> t::format(t::add(fijo, -30, "day"), "%F") ¶              // → 2026-07-24
>> t::format(t::add(t::of(2026, 1, 31), 1, "month"), "%F") ¶ // → 2026-02-28

>> t::diff(t::of(2026, 8, 23), t::of(2026, 7, 24), "day") ¶  // → 30
>> t::diff(t::of(2026, 8, 23), t::of(2026, 7, 24), "month") ¶ // → 0
```

The units are `millisecond second minute hour day week month year`, one spelling each and
in full. Adding a month lands on the same day of the month or on the last one there is —
one month after the 31st of January is the 28th of February, because there is no 31st, and
rolling into March would turn "next month" into the one after. `diff` counts **whole**
units toward zero, which is why the 23rd of August is 0 months after the 24th of July: the
day of the month has not come round yet.

**The digits are always ASCII.** `format` and `today` do not follow the numeral mode, and
that is the point: a date is the one piece of text a program writes for a *machine* to read
back — a filename, a database column, an ISO 8601 field — and `२०२६-०८-२३` is not ISO 8601.
Text for a person is built from `parts`, whose numbers print in whatever script is active.

```zymbol
<# std/time => t
fijo = t::of(2026, 8, 23)
p = t::parts(fijo)
#०९#
>> t::format(fijo, "%F") ¶          // → 2026-08-23
>> p.year "-" p.month "-" p.day ¶   // → २०२६-८-२३
#09#
```

Patterns are the POSIX `date` codes, and only these: `%Y %m %d %H %M %S %L %j %u %z %F %T`
and `%%`. `%F` is `%Y-%m-%d`, `%T` is `%H:%M:%S`, `%L` is the milliseconds, `%j` the day of
the year, `%u` the weekday and `%z` the offset as `±HHMM`. Anything else is refused rather
than passed through.

Bad **data** — month 13, the 29th of a February that has 28, an unknown zone, `%Q` — is a
soft `##Time(...)` you test with `$!`, because a date arriving from a form, a file or a
database column is exactly where that happens. A wrong argument **type** is the program's
own bug and stops it.

```zymbol
<# std/time => t
mal = t::of(2026, 2, 30)
? mal$! {
    >> "esa fecha no existe" ¶      // → esa fecha no existe
}
```

`"local"` is the only part that asks the machine anything, and it is read **at the
instant** rather than once, so a date in January and one in July get their own offsets.
Where the zone cannot be determined it returns a soft error instead of guessing.

**`std/io` — a file's bytes.** `read` gives a text and fails, softly, on a file that is not
UTF-8: `##IO(stream did not contain valid UTF-8)`. `read_bytes(path)` reads any file: it gives
a String with **one Char per byte**, from `0x00` to `0xFF`, and `write_bytes(path, bytes)`
writes each Char back as that byte, so the round trip returns the file as it was (v0.0.12,
D-22). There is no bytes type because none is needed: a byte is the Char of its code, the way
the language already writes one — `0x01` is the byte Ctrl+A sends, `|n|` builds one from a
number and `#|c|` reads it back. Everything a text does works on it: `$#` counts bytes, `b[i]`
is one, `b[i] == 0xFF` compares it, `$?` finds a run of them. A Char past `0xFF` is no byte:
`write_bytes` refuses it with a `##Range` and leaves the file alone.

```zymbol
<# std/io => io
io::write_bytes("bad.txt", "bad " 0xFF 0xFE " utf8")
>> io::read("bad.txt") ¶                 // → ##IO(stream did not contain valid UTF-8)
b = io::read_bytes("bad.txt")
>> b$# " " #|b[5]| " " (b[5] == 0xFF) ¶  // → 11 255 #1
io::write_bytes("copy.txt", b)
>> (io::read_bytes("copy.txt") == b) ¶   // → #1 — the same 11 bytes
io::write("e.txt", "é")
>> 0x|io::read_bytes("e.txt")[1]| ¶      // → 0xC3 — é is C3 A9 in UTF-8
@ f:["bad.txt", "copy.txt", "e.txt"] { io::delete(f) }
```

**`std/io` — a file by parts (v0.0.12, D-36).** `read` and `read_bytes` hold the whole file
at once; a file larger than the program may have is a `##Memory` that `!?` catches, raised
before anything is read. To go through a file of any size, `read_lines(path, from, count)`
reads up to `count` lines starting at the byte `from` and answers with a tuple `(lines,
next)`: the lines, each without its `\n` or `\r\n`, and the byte the next line starts at —
`-1` once the file has ended. `read_bytes_at(path, from, count)` does the same with bytes, one
Char each, as `read_bytes`. Nothing stays open between two calls: the position is a number the
program keeps, so what a call holds is bounded by its `count`, and a program that stops half
way leaves nothing to close. A position counts bytes, not characters; one the function
returned is always the start of a line. A last line with no `\n` is a line, and a final `\n`
leaves no empty line after it — unlike `$/ "\n"`. A line that is not UTF-8 is the soft `##IO`
of `read`; a position under 0 or a count under 1 is a `##Range`.

```zymbol
<# std/io => io
io::write("data.csv", "a,1\nb,2\nc,3\n")
(lines, next) = io::read_lines("data.csv", 0, 2)
>> lines " " next ¶                      // → [a,1, b,2] 8
(lines, next) = io::read_lines("data.csv", next, 2)
>> lines " " next ¶                      // → [c,3] -1

// The loop for a file of any size: here two lines at a time.
total = 0
from = 0
@ { (lines, from) = io::read_lines("data.csv", from, 2)
    @ l:lines { total = total + #|(l $/ ',')[2]| }
    ? from < 0 { @! } }
>> total ¶                               // → 6
io::delete("data.csv")
```

**Error convention.** Type/arity mistakes raise a hard `RuntimeError` (the program is
malformed). Recoverable environmental failures — file not found, network timeout, malformed
JSON, SQL errors — come back as a **soft `Error` value** (`##IO(...)`, `##Network(...)`,
`##Parse(...)`, `##DB(...)`) that you test with `$!` rather than aborting. It is a value,
not a thrown error, so `!? … :!` does not catch it — `$!` does:

```zymbol
<# std/io => io
txt = io::read("no-existe.txt")
? txt$! {
    >> "no se pudo leer" ¶          // soft error captured, no crash
} _ {
    >> txt ¶
}
```

`std/net` is synchronous (no async). `get`/`post`/`post_json` accept an optional trailing
`headers` argument — an array of 2-element `(String, String)` tuples — to reach authenticated
APIs. After the headers comes an optional **time limit** in seconds, an Int or a Float, `0`
or more (v0.0.11); `head` takes it as its second argument. A request that has not finished by
then is a soft `##Network(timeout: no answer within N s)` — `head` is `#0` — and the program
goes on. A request that gives no limit takes the process's own, set by `net::timeout(s)`;
`0` is no limit, in a call (whatever the process's) and in `timeout`. Without either, a
request waits as long as the server takes. `timeout` returns the limit it replaces (`0` when
there was none), so a module that needs another one for a while can put the old one back:

```zymbol
<# std/net => net
net::timeout(10)                         // every request below waits at most 10 s…
vivo = net::head(url, 2)                 // …but this one, 2 s
texto = net::post_json(url, cuerpo, [], 0)  // and this one, as long as it takes
antes = net::timeout(30)                 // 30 s for a while
net::timeout(antes)                      // and back to 10
```

The limit is the process's, as `random::semilla` is: a module that sets it sets it for
whoever imports it too.

**`net::request` — any method, and the whole answer** (v0.0.13). `get` and `post` give the
body of a success or a failure. `request(method, url[, headers[, body[, seconds]]])` gives
what came, whatever its status, as a dictionary `#(status, headers, body)`: a 404 has a body,
and that is where a service says what was wrong.

```text
<# std/net => net
r = net::request("PUT", url, [("Content-Type", "application/json")], cuerpo, 5)
? r$! { >> "nadie contestó: " r ¶ }
_? r.status == 200 { >> r.headers["content-type"] " " r.body ¶ }
_ { >> "el servicio dice " r.status ": " r.body ¶ }
```

- A soft `##Network` means that nobody answered. An answer is never one.
- `headers` is a dictionary, its names in lower case; one that came twice is joined with `, `.
- A body that is not UTF-8 is a soft `##IO` in its place. `request_bytes` is the same function
  with bytes both ways, a String of Chars from `0x00` to `0xFF`.
- `GET` and `HEAD` carry no body, and the method is written in capitals; both are refused
  otherwise.
- Redirections are followed, up to 20, as a browser does. A `POST` moved by a 301, 302 or 303
  becomes a `GET`; any other method stays what it is, body included, except that a 303 makes a
  `GET` of it. `Authorization` is not sent to another machine.
- An address may be written in any script, spaces included: `"{u}/नमस्ते"`. It is sent as the
  URL standard says, and what is already written `%C3%A9` stays. This holds for every function
  of `std/net`.
- So may the name of the machine: `http://españa.example` asks `xn--espaa-rta.example`, the name
  the network knows it by. A name that only looks like another, a Cyrillic `а` for a Latin `a`,
  is another machine and nothing warns of it: check an address that came from outside.
- In the browser, a page only sees the headers the service lets it see.

JSON object ↔ **dictionary** `#(…)` (key order preserved), JSON array ↔ `Array`, null ↔ `Unit`.

> When writing JSON **literals** in source, escape `{` as `\{` (an unescaped `{` starts string
> interpolation). JSON read from a file or the network needs no escaping.

**Data-level i18n with `decode_map`.** The re-export pattern translates *function names*, but
the **keys** of decoded JSON come from the external API and stay in its language
(`数据.candidates[1].content.parts[1].text`). `decode_map(text, map)` decodes **and** renames
object keys recursively, at any depth, so the resulting structure reads in the consumer's
language. The map is a **dictionary** whose keys are the source keys and whose String values
are the new names; keys absent from the map are kept verbatim, and an empty `#()` map makes
`decode_map` behave like `decode`. (`()` is not the empty map — it does not parse: there is no
empty tuple in Zymbol.)

```zymbol
<# std/json => json

datos = json::decode_map(respuesta,
    #(candidates: "候选", content: "内容", parts: "片段", text: "文本"))
>> datos.候选[1].内容.片段[1].文本 ¶   // no English API key leaks into the logic
```

#### `std/db` — vendor-neutral database access (ODBC)

Zymbol bundles **no database engine**: `std/db` speaks **ODBC**, and the OS supplies the
per-engine driver (SQLite, PostgreSQL, MySQL, MS SQL Server, …). The API is identical
across engines — only the connection string changes. SQLite and PostgreSQL are validated
end-to-end in v0.0.7.

> **Availability.** `std/db` requires linking against the system's ODBC driver manager,
> which the prebuilt **Linux and macOS** binaries cannot do (the driver manager loads
> engine drivers with `dlopen`, impossible in a fully static binary) — on those builds
> `<# std/db` reports *module not found*. It **is** included in the Windows binaries
> (ODBC ships with the OS) and in any source build (`cargo build --release`, default
> `db` feature; needs `unixodbc-dev` at build time and `unixodbc` + a driver at runtime).

```zymbol
<# std/db => db

db::connect("c", "Driver=\{SQLite3\};Database=/tmp/demo.db;")
db::exec("c", "CREATE TABLE socios(cod INTEGER PRIMARY KEY, nombre TEXT)")
db::exec("c", "INSERT INTO socios(cod, nombre) VALUES(?, ?)", (1, "O'Brien & Co."))

fila = db::query_one("c", "SELECT cod, nombre FROM socios WHERE cod = ?", (1,))
>> fila.nombre ¶                                        // → O'Brien & Co.
>> db::query_value("c", "SELECT COUNT(*) FROM socios") ¶  // → 1
db::disconnect("c")
```

- **Connection registry**: `connect(name, conn_string)` registers a named connection;
  every other function takes that name as its first argument.
- **Parameter binding**: `exec`/`query`/`query_one`/`query_value` take an optional trailing
  positional-tuple of parameters bound to `?` placeholders — quotes in data are safe by
  construction (no SQL injection by string concatenation).
- **Rows are dictionaries** `#(…)` keyed by column name; `query` returns an array of rows,
  `query_one` a single row, `query_value` a single scalar.
- **`query_one` that matches nothing is a soft error** — `##DB(query_one matched no
  rows)` — so `? fila$!` is the check, and it is the same check that catches a broken
  query. A row that exists but holds a `NULL` in one of its columns is a different
  question: the row is not an error, and the column comes back as `Unit`.

  ```zymbol
  <# std/db => db
  db::connect("c", "Driver=\{SQLite3\};Database=/tmp/demo_nulos.db;")
  db::exec("c", "DROP TABLE IF EXISTS socios")
  db::exec("c", "CREATE TABLE socios(cod INTEGER PRIMARY KEY, nota TEXT)")
  db::exec("c", "INSERT INTO socios(cod, nota) VALUES(1, NULL)")

  ausente = db::query_one("c", "SELECT cod, nota FROM socios WHERE cod = ?", (99,))
  >> ausente$! ¶                       // → #1
  >> ausente ¶                         // → ##DB(query_one matched no rows)

  fila = db::query_one("c", "SELECT cod, nota FROM socios WHERE cod = ?", (1,))
  >> fila$! ¶                          // → #0
  >> "[" fila.nota "]" ¶               // → []
  db::disconnect("c")
  ```

  The row exists, so `fila$!` is `#0`; its `nota` column was `NULL`, so it prints as
  nothing. Two questions, two answers.

  > Before v0.0.9 no rows returned `Unit` too, so `$!` answered `#0` either way and
  > the branch the documentation prescribed could never be taken. A program failed
  > several lines later, on a line that was correct, with a message about tuples.
- `query_value` still returns `Unit` for no rows, and deliberately: its result is one
  scalar, and a scalar column may legitimately *be* `NULL`. There the two emptinesses
  really are the same value.
- **Transactions**: `tx(name, batch)` runs an array of `(sql, params)` tuples atomically;
  low-level `begin`/`commit`/`rollback` plus nested `savepoint`/`release`/`rollback_to`.
- **Utilities**: `exec_script` (multi-statement SQL), `table_exists`.
- SQL failures return a **soft `##DB(...)` error**, tested with `$!` — a value, so a
  `:! ##DB` never sees it; wrong argument types abort hard, like every stdlib module.

### Distributing a Multi-File Program (`.zyp`)

A project with more than one script and shared modules (imports, `</ file.zy />` targets)
can be packaged into a single portable `.zyp` archive — a ZIP of *source*, not a compiled
binary. `zymbol build` is the separate, unrelated feature that produces a native
executable; a `.zyp` still needs a `zymbol` binary to run it.

```bash
zymbol package DIR --script main.zy -o out.zyp   # write the archive
zymbol package DIR --script main.zy --dry-run    # list the closure + warnings, write nothing
zymbol run out.zyp                                # extract to a temp dir and run
zymbol run out.zyp --script 囲碁 --tw             # pick an entry point and an engine
```

#### The manifest (`zyp.toml`)

`DIR` needs a `zyp.toml` declaring one or more `[[script]]` entry points. Without one,
`--script` synthesizes a manifest for the run and prints it so it can be saved for next
time:

```toml
[package]
name = "go"
version = "1.2.0"
engine = ">=0.0.8"   # semver REQUIREMENT — see the warning below
mode = "vm"          # default engine for this package's scripts

[[script]]
name = "go"
path = "go.zy"
default = true
desc = "English"

[[script]]
name = "囲碁"
path = "囲碁.zy"
desc = "日本語"
```

> **Always write `engine = ">=0.0.8"`, never a bare `"0.0.8"`.** A bare version is a *caret*
> requirement, and pre-1.0 a caret matches only that exact version — `"0.0.8"` would refuse
> to run on 0.0.9. `zymbol package` always synthesizes the `>=` form.

`zymbol run` picks the script named by `--script`; failing that, the one marked
`default = true`; failing that, the only entry if there is exactly one.

#### What gets packaged

Packaging is **strict about what it includes** and **permissive about what it can't
resolve**. Starting from the declared scripts, the closure follows module imports and
`</ file.zy />` targets. A `.zy` file that is neither listed nor reachable is never
packaged — an unused file left in the directory stays out, and `--dry-run` says so (W008).

Anything that cannot be resolved statically becomes a **warning, not a failure**, so
`--dry-run` always produces something inspectable:

| Code | Meaning |
|------|---------|
| `W001` | Absolute or `~`-relative import — not reproducible on another machine |
| `W002` | An import resolves to a file that doesn't exist |
| `W003` | `<\ shell \>` present — its arguments are arbitrary expressions, so any `.zy` it runs can't be traced |
| `W004` | A module with `</ />` was reached from more than one entry, whose base directories differ |
| `W005` | A `</ />` target doesn't exist on disk |
| `W006` | The file has lex/parse errors — packaged anyway, but its own dependencies weren't traced |
| `W007` | A dependency reached via `../` lives above the first entry's directory |
| `W008` | `.zy` files in the entry's directory that nothing reaches — not packaged |
| `W009` | `std/db` imported — never packaged (the stdlib is synthetic), but it needs an ODBC driver at run time |
| `W010` | The archive exceeds the recommended size ceiling |
| `W011` | The same file was reached through two different lexical paths |
| `W012` | `zyp.toml` has a key the manifest does not define — left out of `zyp.json` (the description is `desc`, not `description`) |

The one **hard error** is a `[[script]]` that turns out to be a module file: a package whose
entry point can't run isn't permissive, it's broken.

#### Running a package

`zymbol run pkg.zyp` extracts to an ephemeral temp directory and runs from there — it
**never `chdir`s**. This split is deliberate:

- **Code** is read from the temp dir and disappears when the process exits.
- **Data the script writes** does not. A `std/io` write to a relative path lands in your
  real working directory, because it resolves against the process's actual cwd.

Use `--keep-temp` to retain the extraction directory and print its path when debugging.

A `.zyp` defaults to the **register VM**; loose `.zy` files still default to the
tree-walker, so nothing changes for ordinary scripts. Precedence is
`--tw` > `--vm` > manifest `mode` > VM.

#### In the browser

The web playground loads a `.zyp` directly: one tab per source file, named by full relative
path (e.g. `核/盤.zy`), plus a script picker populated from the manifest. The archive
carries a `zyp.json` alongside `zyp.toml` — the same manifest, pre-serialized — so the
browser never has to parse TOML.

---

## 18. Data Operators

### Numeric Eval `#|expr|` — Parse String to Number

Converts a string to its numeric value. Accepts ASCII digits and **any of the 69
Unicode digit scripts** supported by the lexer (Thai, Devanagari, Arabic-Indic,
Klingon pIqaD, etc.). Fail-safe: returns the original string unchanged if conversion
fails, without raising an error.

```zymbol
v1 = #|"42"|
>> v1 ¶    // → 42  (Int)

v2 = #|"3.14"|
>> v2 ¶    // → 3.14  (Float)

v3 = #|"abc"|
>> v3 ¶    // → abc  (original string — fail-safe, no error)

v4 = #|99|
>> v4 ¶    // → 99  (pass-through if already a number)

// Unicode digit strings — same result as ASCII equivalents
v5 = #|"๔๒"|
>> v5 ¶    // → 42  (Thai digits U+0E54, U+0E52)

v6 = #|"४२"|
>> v6 ¶    // → 42  (Devanagari digits U+0967, U+0966)

v7 = #|"٣.١٤"|
>> v7 ¶    // → 3.14  (Arabic-Indic float)
```

> **Note**: `#|"๔๒"| == #|"42"|` — both evaluate to the integer `42`.
> The conversion uses the same normalization as the lexer, so every script
> that the lexer recognizes as integer literals also works inside `#|…|`.

### Type Metadata `expr#?`

Returns tuple `(type_symbol, count, value)`. The symbol names the type and the
`count` means something different for each:

| Type | symbol | `count` meaning |
|------|--------|----------------|
| Int, Float | `###`, `##.` | number of characters in the string representation |
| String | `##"` | character length |
| Char | `##'` | always `1` |
| Bool | `##?` | always `1` |
| Array | `##]` | number of elements |
| Declared mix `#[…]` | `##[` | number of elements |
| Positional tuple | `##)` | number of fields |
| Dictionary | `##(` | number of keys |
| Function, lambda | `##()`, `##->` | arity (number of parameters) |
| Error | its class — `##IO`, `##Parse`, `##DB`, … | length of the error message |
| Unit | `##_` | `0` |

> **The four collections each have their own symbol** (v0.0.9). Before, an array
> and a dictionary answered alike, so a program could not ask what it was
> holding without taking the value apart.

```zymbol
ti = 42#?
>> ti ¶    // → (###, 2, 42)

tf = 3.14#?
>> tf ¶    // → (##., 4, 3.14)

ts = "hello"#?
>> ts ¶    // → (##", 5, hello)

tc = 'A'#?
>> tc ¶    // → (##', 1, A)

// Functions and lambdas — count is arity
double(x) { <~ x * 2 }
f = double
>> f#? ¶              // → (##(), 1, <funct/1>)

lam = (a, b) -> a + b
>> lam#? ¶            // → (##->, 2, <lambd/2>)

// The four collections
>> [1,2,3]#? ¶        // → (##], 3, [1, 2, 3])
>> #[1,"x"]#? ¶       // → (##[, 2, [1, x])
>> (1,"x")#? ¶        // → (##), 2, (1, x))
>> #(k: 1, j: 2)#? ¶  // → (##(, 2, #(k: 1, j: 2))

// Ask for a type: what comes back is a String
>> (([1,2]#?)[1] == "##]") ¶   // → #1

// Extract just the type — the postfix chains, no binding needed
>> 42#?[1] ¶          // → ###
meta = 42#?
>> meta[1] ¶          // → ###
```

**The symbol is text**, and it is compared as text: `t == "##]"`, or `"##]" =>` in a `??`. Written
bare, `t == ##]` is refused, and the error says so. `##_` is the only one that is also a value.

**Display format**: named functions show as `<funct/N>`, anonymous lambdas as `<lambd/N>`, where `N` is the arity.

### Precision: Rounding and Truncation

```zymbol
pi = 3.14159265

r2 = #.2|pi|
>> r2 ¶    // → 3.14  (round to 2 decimal places)

r4 = #.4|pi|
>> r4 ¶    // → 3.1416

t2 = #!2|pi|
>> t2 ¶    // → 3.14  (truncate, not round)

// A half goes away from zero, and it is the digits you see that are rounded,
// not the binary value stored behind them (v0.0.13; v0.0.12 gave 1)
h = #.2|1.005|
>> h ¶    // → 1.01

// Also works on numeric strings
rstr = #.2|"19.876"|
>> rstr ¶    // → 19.88

// Rounding to 0 decimals — result is Float but displayed without .0
r0 = #.0|19.9|
>> r0 ¶    // → 20
t0 = #!0|19.9|
>> t0 ¶    // → 19
```

### Type Conversion Casts

Three prefix operators convert between Int and Float:

| Operator | Name | Behaviour |
|----------|------|-----------|
| `##.expr` | ToFloat | Converts Int or Float to Float |
| `###expr` | ToIntRound | Converts Float to Int, rounding (half away from zero) |
| `##!expr` | ToIntTrunc | Converts Float to Int truncating toward zero |

> **Convention**: `##.` mirrors `#.N` (round/decimal), `##!` mirrors `#!N` (truncate).
> `###` is a dedicated rounding cast with no decimal-precision argument.

None of the three takes a character. A character's code is `#|c|` and a code's character
is `|n|` ([Base Literals and Conversions](#base-literals-and-conversions)): `#|'A'|` is `65`
and `|65|` is `'A'`.

> **Removed in v0.0.12** (D-24): `##'n`, the cast from a code to its character, and `##!`
> on a `Char`. Both are refused before the program runs, with a line that names `|n|` and
> `#|c|` (D-25).

```zymbol
i = 42
f = 3.7

// Int → Float
fi = ##.i
>> fi ¶    // → 42  (Float type — displayed without .0 when integer-valued)

// Float → Int (round — 3.7 rounds to 4)
ir = ###f
>> ir ¶    // → 4

// Float → Int (truncate — 3.7 truncates to 3)
it = ##!f
>> it ¶    // → 3

// Negative values
nf = -2.9
>> ###nf ¶    // → -3  (rounds away from zero)
>> ##!nf ¶    // → -2  (truncates toward zero)

// Works on any expression
>> ###(7 / 2) ¶      // → 4  (3.5 rounds to 4)
>> ##!(7 / 2) ¶      // → 3  (3.5 truncates to 3)
```

### Number Formatting

```zymbol
// Comma-separated format for large numbers
nfmt = 1234567
fmt = #,|nfmt|
>> fmt ¶    // → 1,234,567

// With inline precision: round (.N) or truncate (!N)
pi = 3141592.653
>> #,.2|pi| ¶    // → 3,141,592.65  (round to 2 decimal places)
>> #,!2|pi| ¶    // → 3,141,592.65  (truncate to 2 decimal places)

// Scientific notation
xsci = 12345.678
sci = #^|xsci|
>> sci ¶    // → 1.2345678e4

// With inline precision: round (.N) or truncate (!N)
>> #^.3|xsci| ¶    // → 1.235e4  (round to 3 significant digits)
>> #^!3|xsci| ¶    // → 1.234e4  (truncate to 3 significant digits)
```

#### An operator is written together

A precision or format operator is one symbol, written in pieces that touch: the
operator (`#.`, `#!`, `#,`, `#^`), the `.` or `!` of an inline precision, the
count, and the `|` that opens the value. A blank or a comment between two pieces
is refused, with the diagnostic of the piece that is not where it should be. The
value between the bars is an ordinary expression and keeps its blanks.

```
#.2|v|        ✓
#.2| v |      ✓  the blanks are inside the value
#. 2|v|       ✗  expected a decimal count after '#.'
#.2 |v|       ✗  expected '|' after precision
#, .2|v|      ✗  expected '|' after format operator '#,'
#,.2 |v|      ✗  expected '|' after format operator '#,'
```

#### Separators and the numeral mode

A formatted number's digits follow the active numeral mode, exactly as `>>` does
— and so do its separators, where the script has separators of its own.

```zymbol
sep = 1234567.89

#٠٩#
>> sep ¶           // → ١٢٣٤٥٦٧٫٨٩
>> #,.2|sep| ¶     // → ١٬٢٣٤٬٥٦٧٫٨٩

#०९#
>> #,.2|sep| ¶     // → १,२३४,५६७.८९
#09#
```

Two rules, to be read together:

- **The language fixes the pair.** `,` groups the thousands and `.` divides the
  decimals, in every script, and it never inverts. A program that wants
  `100.000,00` builds it; no mode and no argument makes the engine do it. This
  is deliberate — the moment the pair becomes settable, every program that reads
  a number has to ask which way round it was written.
- **The script chooses how that pair is drawn**, when it has a drawing of its
  own. The bar is that Unicode name the character a numeric separator *for that
  script*, and exactly one script clears it: Arabic, through U+066B ARABIC
  DECIMAL SEPARATOR and U+066C ARABIC THOUSANDS SEPARATOR, for both of its digit
  blocks. The other 67 scripts write `.` and `,`, which is what they do in
  practice; a Devanagari-specific decimal point would be an invention.

Reading is script-blind, writing is not. `٤٫٧٥` and `٤.٧٥` are the same number —
as a literal and through `#|…|` — and only the active mode decides which one is
written. That is what keeps *what the program writes, the program can read back*
true for floats.

`#,` is the only operator in the language that emits a thousands separator,
because it is the only one whose result is text rather than a number. That is
also why its output is the one thing `#|…|` hands straight back instead of
parsing.

### Base Literals and Conversions

```zymbol
// Literals in different bases (result: a Char, the character with that code)
a = 0x41        // hexadecimal → 'A'
b = 0b01000001  // binary → 'A'
c = 0o101       // octal → 'A'
d = 0d65        // explicit decimal → 'A'
e = 0xFF        // beyond ASCII, still a Char: 'ÿ'

>> a ¶       // → A
>> b ¶       // → A
>> e ¶       // → ÿ
>> #|e| ¶   // → 255

// Three doors, one per result (D-25): a base gives the text in that base,
// the bare bars |…| give the character, and #|…| gives the number
caracter = 'A'
numero = 65
>> 0x|caracter| " " 0d|caracter| " " 0o|caracter| " " 0b|caracter| ¶   // → 0x41 0d65 0o101 0b01000001
>> 0d|numero| " " 0d|"0b01000001"| " " 0d|0o101| ¶                    // → 0d65 0d65 0d65
elemento = 0d|caracter|
>> |elemento| " " |numero| " " |"0d{numero}"| " " |"0x41"| ¶           // → A A A A
>> #|caracter| " " #|elemento| " " #|"0x41"| ¶                        // → 65 65 65
>> |#|'a'| + 1| ¶                                                     // → b
!? {
    >> |1114112| ¶
} :! ##Range {
    >> "no character" ¶                                               // → no character
}
hex = 0x|255|    // Int → hex string → "0xFF"
oct = 0o|8|      // Int → octal string → "0o010"
neg = 0x|(0 - 255)|  // a negative one: the sign in front → "-0xFF" (v0.0.11)
>> 0x|0| " " 0x|'€'| " " 0b|256| ¶                 // → 0x00 0x20AC 0b100000000
```

**Three doors** (v0.0.12, D-25). A number has no base: a base is a way of writing it. So
each prefix gives *the text in that base* — `0x|'A'|` is `"0x41"` and `0d|'A'|` is
`"0d65"` — and the two other results have doors of their own: the bare bars `|…|` give the
character, and `#|…|` gives the number. All three take a Char, an Int, or a text written in
any base: the text may carry a sign and any of the four prefixes, so `0d|"0b01000001"|`,
`|"0x41"|` and `#|"0x41"|` read it in binary or hexadecimal whatever door they go through.
Without a prefix, the digits are read in the base of the door — `0x|"41"|` is `"0x41"` —
and in decimal for `|…|` and `#|…|`. A character is a number, its code: `#|'7'|` is `55`;
the value of a digit is the text's reading, `#|"{c}"|`, in any of the 69 scripts.

For `|…|`, only a Char, an Int or a text is a code — a Float, even a whole one, is a
`##Type` error — and a code with no character, past `0x10FFFF`, a surrogate
(`0xD800`–`0xDFFF`) or below 0, is a `##Range` error. A text in a base whose number is past
the integer range is a `##Range` error too, and digits that are not of the base a `##Parse`.

Two bars together are one token, `||`: write `|(#|c| + 1)|`, or a name in between, when one
door goes inside another and the inner one would close against the outer.

The doors replaced `##'n` and `##!c`, removed in v0.0.12 (D-24). For a day of v0.0.12 the
decimal was the one base whose result was not text — `0d|'A'|` was `65` — which is what D-25
undid: the four bases now answer the same kind of thing.

**Never fewer digits than a byte** (v0.0.12, D-23). The elements in hexadecimal, octal and
binary are texts, and a Char or an Int written in them takes at least the digits of `0xFF`
in that base — `0x00`…`0xFF`, `0o000`…`0o377`, `0b00000000`…`0b11111111` — so the 256 bytes
line up in a column; a larger value takes the digits it needs. These are the forms a byte's
literal already takes, and `|t|` reads any of them back as the Char. Until v0.0.11 `0x`
and `0d` were padded to four, the width of a code point, and `0b` and `0o` not at all.

---

## 18b. Numeral Modes

Zymbol can display numbers in any of **69 Unicode digit scripts** — Devanagari,
Arabic-Indic, Thai, Klingon pIqaD, Mathematical Bold, LCD segments, and more.
Numeral mode only affects how a value is turned into **displayed text** — `>>`,
`>>~`, string interpolation, juxtaposition and `$++` all format Int/Float/Bool
through the active script; internal arithmetic always uses binary integers and
IEEE-754 floats regardless of the active script.

### Mode-Switch Token `#d0d9#`

Write the digit `0` and digit `9` of the target script, enclosed in `#…#`:

```zymbol
#०९#    // activate Devanagari  (U+0966–U+096F)
#٠٩#    // activate Arabic-Indic (U+0660–U+0669)
#๐๙#    // activate Thai         (U+0E50–U+0E59)
#09#    // restore ASCII (always safe — never display-affected)
```

The token is **purely a runtime directive** — it emits no output and leaves no
variable. One mode-switch persists until the next one.

**The mode is global to the process, not to the file.** Reaching a mode-switch
anywhere — inside a function, inside an imported module — changes how every
subsequent `>>` formats numbers, in every module and in the main program:

```zymbol
// script/setter.zy
# .script_setter {
    #> { activate }
    activate(code) { ? code == "sa" { #०९# }  <~ 0 }
}
```
```zymbol
// main.zy
<# ./script/setter => s
<# ./script/other  => other
s::activate("sa")
other::show(42)       // → ४२   (a different file)
>> "here: " 42 ¶      // → ४२
```

That is what makes the mode usable as an i18n layer: a language dispatcher can
pick the digit script along with the language, and no drawing code needs to
know which one is active. See `USERAPPI18N.md` §"Third mechanism" for the
pattern and its two traps.

### Output Under an Active Mode

Once a mode is active, `>>` formats all numeric values through it:

```zymbol
n = 42
>> n ¶          // → 42  (ASCII, default)

#०९#
>> n ¶          // → ४२  (Devanagari)
>> 3.14 ¶       // → ३.१४
>> 1 + 2 ¶      // → ३

#09#
>> n ¶          // → 42  (back to ASCII)
```

### Every String-Building Path, Not Just `>>`

A number rarely stays on its own — it gets folded into a label, a HUD readout,
a chat line. Interpolation, juxtaposition (`"a" b`) and `$++` all reach for the
same numeral-aware conversion `>>` uses, so a number baked into a composed
string still comes out in the active script:

```zymbol
#०९#
n = 42

y = "{n}"          // interpolation
>> y ¶             // → ४२

z = "n=" n         // juxtaposition (BinaryOp::Concat)
>> z ¶             // → n=४२

w = "n=" $++ n     // $++
>> w ¶             // → n=४२

>> [1, 2, 3] ¶     // → [१, २, ३]  (elements, not brackets)
>> (7, 8) ¶        // → (७, ८)
```

Positioned output converts too. It is shown on its own because `>>~` writes a cursor
escape ahead of the value, so its output is not comparable line by line:

```zymbol
#०९#
n = 42
>>~ (1, 1) > n     // prints ४२ at row 1, col 1
```

The mode reaches *inside* collections: a number does not stop being a number by
sitting in a list. Brackets, parentheses, commas, the `-` sign and the decimal
`.` stay ASCII — only digits change.

Only `Value::to_display_string()` itself — the bare, context-free conversion
with no access to which mode is active — has no numeral awareness. Every
runtime call site that turns a value into text goes through the active mode
instead of that bare conversion, so there is no place left where a number
silently reverts to ASCII while the mode is on.

### Intent and Responsibility

`#d0d9#` is a statement about how *this program* writes numbers, and Zymbol
takes it literally: the mode applies to text the program later uses as data, not
only to text a human reads.

```zymbol
#०९#
n = 42

io::write("dato{n}.txt", "…")   // creates dato४२.txt — not dato42.txt
r = <\ "echo {n}" \>            // runs: echo ४२
b = ("{n}" == "42")             // #० — different strings, same number
```

This is intent, not a leak: the language does not second-guess which of your
strings are labels and which are file names. What the mode never touches is a
serialization format with its own grammar — `json::encode` always emits ASCII
digits, so encoded data stays parseable by everything else.

Two practical consequences, both the developer's to manage:

- If a value must stay ASCII, build it while the mode is off (or hand ASCII back
  with `#09#` first). Juxtaposing a raw `Int` into a `<\ … \>` command
  (`<\ "echo " n \>`) also keeps ASCII: the shell path converts values itself.
- Reading the digits back always works — see *Reading Numerals Back* below.

### Reading Numerals Back

Output and input are symmetric: every numeric cast accepts digits from any of
the 69 supported scripts, so a program can re-read what it just printed and a
user can type what they were just shown.

```zymbol
#०९#
n = 120
s = "{n}"          // ← "१२०"

>> #|s| ¶          // → १२०  (parsed as the Int 120, rendered in the mode)
>> #.0|s| ¶        // → १२०  (round: same normalization)
```

Typed input normalises the same way — this one waits for a person, so it is shown on
its own rather than run as an example:

```zymbol
<<### edad         // accepts ४२ and 42 alike
```

The `-` sign and the decimal `.` are read as ASCII, matching how they are
written. A string that is not a number at all is still rejected — `#.1|"abc"|`
raises `cannot convert string 'abc' to number for rounding` in every engine, and
its kind is `##Parse`: reading the text as a number is what failed.

### Boolean Output

Booleans always print with an ASCII `#` prefix followed by the **active digit**
for `0` (false) or `1` (true). This guarantees `#0` (false) is always visually
distinct from `0` (integer zero) in every script:

```zymbol
>> #1 ¶         // → #1   (ASCII default)
>> #0 ¶         // → #0

#०९#
>> #1 ¶         // → #१   (Devanagari — # stays ASCII)
>> #0 ¶         // → #०

x = 28 > 4
>> x ¶          // → #१   (comparison result follows active mode)
```

See [§18b — Booleans Across Numeral Scripts](#booleans-across-numeral-scripts)
for the complete reference including native literals, conditions, match, and all
supported scripts.

### Native Digit Literals in Source Code

Digit characters from any supported block are valid **numeric literals** in
source code — in loop ranges, modulo operands, comparisons, and assignments:

```zymbol
#०९#

// All of these are valid integer literals:
n = ४२         // same as n = 42
@ i:१..१५ {   // range 1..15 in Devanagari digits
    ? i % १५ == ० { >> "FizzBuzz" ¶ }
    _? i % ३  == ० { >> "Fizz" ¶ }
    _? i % ५  == ० { >> "Buzz" ¶ }
    _ { >> i ¶ }
}
```

Native digit literals and ASCII digit literals are interchangeable — the
lexer normalises both to the same internal integer value.

### Booleans Across Numeral Scripts

#### Writing boolean literals

`#` followed by the digit `0` or `1` of **any** supported script lexes as a
boolean literal identical to ASCII `#0` / `#1`. The `#` prefix is always an
ASCII `#` — only the digit after it varies:

| Script | False | True | Mode token |
| ------ | ----- | ---- | ---------- |
| ASCII (default) | `#0` | `#1` | `#09#` |
| Devanagari | `#०` | `#१` | `#०९#` |
| Arabic-Indic | `#٠` | `#١` | `#٠٩#` |
| Ext. Arabic-Indic | `#۰` | `#۱` | `#۰۹#` |
| Bengali | `#০` | `#১` | `#০৯#` |
| Gurmukhi | `#੦` | `#੧` | `#੦੯#` |
| Gujarati | `#૦` | `#૧` | `#૦૯#` |
| Tamil | `#௦` | `#௧` | `#௦௯#` |
| Telugu | `#౦` | `#౧` | `#౦౯#` |
| Kannada | `#೦` | `#೧` | `#೦೯#` |
| Thai | `#๐` | `#๑` | `#๐๙#` |
| Myanmar | `#၀` | `#၁` | `#၀၉#` |
| Math Bold | `#𝟎` | `#𝟏` | `#𝟎𝟗#` |
| Klingon pIqaD | `#`+U+F8F0 | `#`+U+F8F1 | `#`+U+F8F0+U+F8F9+`#` |

#### Boolean literals in conditions and expressions

Native-script boolean literals can be used anywhere `#0`/`#1` is valid —
conditions, logical operators, assignments, comparisons:

```zymbol
#०९#

// Condition
? #१ {
    >> "सत्य" ¶     // → सत्य  (true branch taken)
}

// Assignment
सक्रिय = #१
>> सक्रिय ¶        // → #१

// Logical operators (input and output both in active script)
>> (#१ && #०) ¶    // → #०
>> (#१ || #०) ¶    // → #१
>> !#० ¶           // → #१
```

```zymbol
#٠٩#

// Arabic-Indic example
? #١ {
    >> "صحيح" ¶    // → صحيح
}
نشط = #١
>> نشط ¶           // → #١
>> (#١ && #٠) ¶   // → #٠
```

#### Comparison results follow the active mode

All comparison operators (`==`, `<>`, `<`, `>`, `<=`, `>=`) return a Bool.
Under an active numeral mode, the result is displayed in the active script:

```zymbol
a = 28
b = 4

// ASCII (default)
>> (a > b) ¶     // → #1
>> (a < b) ¶     // → #0
>> (a == b) ¶    // → #0

#๐๙#
>> (a > b) ¶     // → #๑   (true  in Thai)
>> (a < b) ¶     // → #๐   (false in Thai)

#০৯#   // activate Bengali digits
// the comparison value itself is still Bool — only display changes
বড় = a > b
>> বড় ¶       // → #১   (Bengali true)
```

#### Match on booleans in any script

Boolean values can be matched with `??` using any script's `#0`/`#1`:

```zymbol
#०९#

x = ५ > ३     // Bool — evaluates to true (#१)

?? x {
    #१ => { >> "हाँ" ¶ }     // → हाँ
    #०  => { >> "नहीं" ¶ }
}
```

#### Key invariant: `#` prefix always ASCII

No matter which numeral mode is active, the `#` separator is always the
ASCII `#` (U+0023). This means:

- `#0` and `#०` are the same boolean (false) — both lex identically
- The printed representation `#` + native-digit is never ambiguous with an
  integer: `0` (integer zero) vs `#0` (boolean false) remain visually distinct
  in every script

### Supported Digit Scripts — 69 Blocks

| Script | Range | Digits |
| ------ | ----- | ------ |
| ASCII | U+0030–U+0039 | `0123456789` |
| Arabic-Indic | U+0660–U+0669 | `٠١٢٣٤٥٦٧٨٩` |
| Ext. Arabic-Indic | U+06F0–U+06F9 | `۰۱۲۳۴۵۶۷۸۹` |
| NKo | U+07C0–U+07C9 | `߀߁߂߃߄߅߆߇߈߉` |
| Devanagari | U+0966–U+096F | `०१२३४५६७८९` |
| Bengali | U+09E6–U+09EF | `০১২৩৪৫৬৭৮৯` |
| Gurmukhi | U+0A66–U+0A6F | `੦੧੨੩੪੫੬੭੮੯` |
| Gujarati | U+0AE6–U+0AEF | `૦૧૨૩૪૫૬૭૮૯` |
| Oriya | U+0B66–U+0B6F | `୦୧୨୩୪୫୬୭୮୯` |
| Tamil | U+0BE6–U+0BEF | `௦௧௨௩௪௫௬௭௮௯` |
| Telugu | U+0C66–U+0C6F | `౦౧౨౩౪౫౬౭౮౯` |
| Kannada | U+0CE6–U+0CEF | `೦೧೨೩೪೫೬೭೮೯` |
| Malayalam | U+0D66–U+0D6F | `൦൧൨൩൪൫൬൭൮൯` |
| Sinhala Archaic | U+0DE6–U+0DEF | `𑇐𑇑𑇒𑇓𑇔𑇕𑇖𑇗𑇘𑇙` |
| Thai | U+0E50–U+0E59 | `๐๑๒๓๔๕๖๗๘๙` |
| Lao | U+0ED0–U+0ED9 | `໐໑໒໓໔໕໖໗໘໙` |
| Tibetan | U+0F20–U+0F29 | `༠༡༢༣༤༥༦༧༨༩` |
| Myanmar | U+1040–U+1049 | `၀၁၂၃၄၅၆၇၈၉` |
| Myanmar Shan | U+1090–U+1099 | `႐႑႒႓႔႕႖႗႘႙` |
| Khmer | U+17E0–U+17E9 | `០១២៣៤៥៦៧៨៩` |
| Mongolian | U+1810–U+1819 | `᠐᠑᠒᠓᠔᠕᠖᠗᠘᠙` |
| Mathematical Bold | U+1D7CE–U+1D7D7 | `𝟎𝟏𝟐𝟑𝟒𝟓𝟔𝟕𝟖𝟗` |
| Mathematical Double-struck | U+1D7D8–U+1D7E1 | `𝟘𝟙𝟚𝟛𝟜𝟝𝟞𝟟𝟠𝟡` |
| Mathematical Sans-serif | U+1D7E2–U+1D7EB | `𝟢𝟣𝟤𝟥𝟦𝟧𝟨𝟩𝟪𝟫` |
| Math Sans-serif Bold | U+1D7EC–U+1D7F5 | `𝟬𝟭𝟮𝟯𝟰𝟱𝟲𝟳𝟴𝟵` |
| Mathematical Monospace | U+1D7F6–U+1D7FF | `𝟶𝟷𝟸𝟹𝟺𝟻𝟼𝟽𝟾𝟿` |
| Segmented/LCD | U+1FBF0–U+1FBF9 | `🯰🯱🯲🯳🯴🯵🯶🯷🯸🯹` |
| Klingon pIqaD ¹ | U+F8F0–U+F8F9 | _(CSUR PUA — requires pIqaD font)_ |
| _(+43 additional BMP and SMP scripts)_ | | _(see `interpreter/crates/zymbol-lexer/src/digit_blocks.rs`)_ |

> ¹ Klingon pIqaD digits live in the ConScript Unicode Registry (CSUR) Private
> Use Area. They render correctly only with a pIqaD-capable font such as
> _pIqaD-qolqoS_.

### Scope and Persistence

- Mode is **interpreter-global, not file-local** — a program starts in ASCII
  mode, and a `#d0d9#` anywhere changes the mode for *everything* executed
  afterwards, including the caller that imported the module which switched it.
  Both engines agree on this.
- Mode changes take effect **immediately** at the statement that contains
  `#d0d9#` and persist until the next mode-switch — there is no implicit reset
  at a file, module, or function boundary.
- Therefore a module function that renders in a non-ASCII script **must reset
  the mode itself**, or it silently reformats every number the rest of the
  program prints:

  ```zymbol
  mI'(n) {
      #<d0><d9>#        // activate the target script
      s = "{n}"         // interpolation now renders in it
      #09#              // MANDATORY: hand ASCII back to the caller
      <~ s
  }
  ```

  Without the `#09#` line, a caller doing `>> 120 ¶` after calling `mI'`
  prints in the callee's script. This is what makes a per-locale number
  formatter possible at all — see `Hol/tlhIngan.zy` in zyKlingonGalaxy.
- The REPL respects the active mode: expression results are displayed in the
  currently active script.

### Rules Summary

| Rule | Detail |
| ---- | ------ |
| Default mode | ASCII (`0`–`9`) |
| Activation token | `#d0d9#` — zero and nine of any supported block |
| Affected output | `>>`, `>>~`, interpolation, juxtaposition, `$++` — for Int, Float, Bool, including the ones inside arrays and tuples |
| Unaffected | String content itself, Char, Array brackets, Tuple parentheses, commas, `json::encode` |
| Bool prefix | `#` always ASCII; digit adapts to active script |
| Literals | Any script's digits valid as integer literals in source |
| Numeric casts | `#\|…\|`, `#.N\|…\|`, `#!N\|…\|`, `<<###`, `<<#.` read digits from any script |
| Float decimal point | Always ASCII `.` regardless of active mode |
| Text used as data | Follows the mode too (file names, shell commands) — intended, and the developer's to validate |
| Reset to ASCII | `#09#` |

---

## 19. Shell Integration

### BashExec `<\ cmd \>`

Executes a system command and captures stdout + stderr:

```zymbol
// Capture result as string
date = <\ "date +%Y-%m-%d" \>
>> "Today: " date ¶

// Variable in command (identifier or string interpolation)
file = "data.txt"
content = <\ "cat " file \>
>> content

// String interpolation inside command string
dir = "/tmp"
listing = <\ "ls {dir}" \>
>> listing ¶

// Arithmetic via shell
result = <\ "echo 'scale=2; 355/113' | bc" \>
>> result ¶
```

> **Note**: Trailing `\n` is stripped automatically (consistent with shell `$(...)` substitution).
> Internal newlines are preserved. Add `¶` explicitly when needed.

**What you write is the command; a value is data** (v0.0.11). The text written in
`<\ … \>` goes to the shell as it is — pipes, redirections, quotes and all. Every
value placed in it, side by side or as `{name}`, reaches the shell as **exactly one
word**, quoted: a space, a `'`, a `;` or a `$( )` inside it is text, not syntax.

```zymbol
v = "x; echo INYECTADO"
>> <\ "echo [" v "]" \> ¶              // → [x; echo INYECTADO]
nombre = "mi informe.txt"
>> <\ "printf '%s|' " nombre \> ¶      // → mi informe.txt|
>> <\ "printf '%s|' {nombre}" \> ¶     // → mi informe.txt|
```

So never put quotes around a value yourself: `<\ "test -f " ruta \>`, not
`<\ "test -f '" ruta "'" \>` — the value already arrives quoted, and the quotes written
around it would make a different word. Before v0.0.11 a value was pasted in as it was:
`v` above ran a second command, `nombre` became two arguments, and a `'` in a value
broke every command that quoted it by hand (`interpreter/AGENTIC.md`, G2). A value only
the program builds is still data — to run a command assembled at run time, write the
parts that are command in the literal. Through `cmd.exe` (Windows with no POSIX shell),
a value holding `"`, `%` or a line break cannot be passed as one word and gives a soft
`##IO` error instead of running.

**A command that fails is an error value.** A status other than 0 gives a soft
`##IO` error whose message starts with the status — `exit 3`, then `: ` and what
the command said (its stderr, or its stdout when it wrote nothing to stderr). A
status of 0 gives the output, as always. Read it back with a pattern:

```zymbol
ver(r) {
    <~ ?? r {
        ##IO(m) => ("falló: " m)
        _       => ("salida: " r)
    }
}
>> ver(<\ "echo hola" \>) ¶                  // → salida: hola
>> ver(<\ "echo sin permiso >&2; exit 2" \>) ¶  // → falló: exit 2: sin permiso
```

A command whose failure is part of the normal flow — `printenv` of a variable that
is not set, a `grep` that finds nothing — is tested with `$!` where it used to be
tested for `""`. Before v0.0.10 a failed command and one that printed nothing were
the same empty string (GAP-GOL-011).

A **collection** placed in the command becomes shell words: one per element, at
any depth, each quoted — not its display form, whose `(`, `[` and `#` the shell
would read as syntax or as a comment. A **function** cannot be placed in a command
at all, not even inside a collection:

```zymbol
files = ["a.txt", "b.txt"]
>> <\ "echo " files \> ¶        // → a.txt b.txt
pair = (3, "x")
>> <\ "echo " pair \> ¶         // → 3 x
partes = ["uno dos", "tres"]
>> <\ "printf '%s|' " partes \> ¶   // → uno dos|tres|
```

### Execute Script `</ file.zy />`

Executes another Zymbol script and captures its output:

```zymbol
output = </ ./subscript.zy />
>> output
```

**Arguments.** The words after the path are the subscript's command line — what
its `><` reads — written as a shell line is written, and literal like the path:

```zymbol
lista = </ ./app.zy -L es --list />
malo  = </ ./app.zy -R "B3 S23" -b />      // a quoted word may hold blanks
```

With no words after the path, the subscript inherits its caller's arguments. The
path stays literal on purpose: `zymbol package` reads which files a program can
reach without running it.

A subscript that **gives** a status other than 0 (`<~ 3` at its top level) returns
a soft `##IO` error, `##IO(exit 3: <what it printed>)`, read back as above. A
subscript that **fails** — a runtime error — is still raised, carrying what
`zymbol run` would have written, and a `:!` catches it. Reporting a failure and
crashing are two different things. A subscript that is **not there** raises
`file not found: …`, an `##IO`.

> For a list of bugs fixed in each version, see [CHANGELOG.md](CHANGELOG.md).

---

## 20. Verified Examples

### FizzBuzz

```zymbol
@ i:1..100 {
    ? i % 15 == 0 { >> "FizzBuzz" ¶ }
    _? i % 3 == 0 { >> "Fizz" ¶ }
    _? i % 5 == 0 { >> "Buzz" ¶ }
    _ { >> i ¶ }
}
```

### Fibonacci (iterative)

```zymbol
fib(n) {
    ? n <= 1 { <~ n }
    a = 0
    b = 1
    @ i:2..n {
        tmp = a + b
        a = b
        b = tmp
    }
    <~ b
}
>> fib(10) ¶    // → 55
>> fib(30) ¶    // → 832040
```

### Bubble Sort

```zymbol
bsort(arr<~) {
    n = arr$#
    @ i:1..(n-1) {
        @ j:1..(n-i) {
            ? arr[j] > arr[j+1] {
                tmp = arr[j]
                arr[j]$~ arr[j+1]
                arr[j+1]$~ tmp
            }
        }
    }
}

data = [64, 34, 25, 12, 22, 11, 90]
bsort(data<~)
>> data ¶    // → [11, 12, 22, 25, 34, 64, 90]
```

### Functional Pipeline

```zymbol
// Filter passing grades, compute average
scores = [45, 78, 92, 33, 88, 67, 55, 91, 42, 76]

passing = scores$| (x -> x >= 60)
total = passing$< (0, (acc, x) -> acc + x)
count = passing$#
average = total / count
n_scores = scores$#

>> "Total scores: " n_scores ¶
>> "Passing: " count ¶
>> "Average (passing): " average ¶
```

### Complete Module Example

```zymbol
// file: calc.zy
# calc {
    #> {
        add
        subtract
        multiply
        get_version
    }

    _VERSION := "1.0"

    add(a, b)      { <~ a + b }
    subtract(a, b) { <~ a - b }
    multiply(a, b) { <~ a * b }
    get_version()  { <~ _VERSION }
}
```

```zymbol
// file: main.zy
<# ./calc => c

>> c::add(10, 5) ¶          // → 15
>> c::subtract(10, 5) ¶     // → 5
>> c::multiply(3, 7) ¶      // → 21
ver = c::get_version()
>> "version: " ver ¶        // → version: 1.0
```

### Error Handling with Type Parsing

```zymbol
parse_number(s) {
    n = #|s|
    meta = n#?
    type = meta[1]
    ? type == "##\"" {
        <~ "not a number: " + s
    }
    <~ n
}

!? {
    r1 = parse_number("42")
    >> "r1=" r1 ¶
    r2 = parse_number("abc")
    >> "r2=" r2 ¶
} :! {
    >> "error: " _err ¶
} :> {
    >> "done" ¶
}
```

---

