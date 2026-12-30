# Zymbol for LLMs — v0.0.13

Dense, executable-verified brief. Every rule of § 1 and every bullet of § 12 stands
behind a probe that runs in all three engines, and so do most sentences in between:
`zyquality/docs/llm_verify.py` (`zyq suite --only llm`) runs them against the binary and
fails when one stops holding, when a quoted sentence is edited away, or when a rule is
added with nothing that runs. Last green against `zymbol 0.0.13`. Canonical sources: `GUIDE.md` (tutorial), `REFERENCE.md` (limits + full
symbol table), `SYMBOLS.md` (why each mark has its shape), `AGENTIC.md` (what
holds, and what does not, when the code is generated rather than written).

**Zymbol has no keywords in any human language.** Every construct is a mark: `?` if,
`@` loop, `<~` return, `>>` output, `#1` true. Identifiers may be in any script
(Spanish, 日本語, العربية, pIqaD, emoji). `//` is the only comment form.

```bash
zymbol run f.zy        # register VM (default)   zymbol check f.zy   # parse+semantic, follows imports
zymbol run --tw f.zy   # tree-walker             zymbol fmt f.zy --write
zymbol run app.zyp     # .zyp bundle (VM too)    zymbol repl
```

Three engines must agree: `zytw` (Rust tree-walker), `zyvm` (Rust register VM),
`zyjs` (browser, `web/src/zymbol/zymbol.js`). A fourth, `zyml` (OCaml), was
retired on 2026-08-17; it appears in this document only as history.

---

## 1. Fifteen rules that make code wrong while still parsing

1. **Indices are 1-based.** `a[1]` first, `a[-1]` last. Slices include **both** ends: `a$[1..3]` = 3 items.
2. **`>>` never adds a newline.** End with `¶` (or `\\`). `>> ¶` = blank line.
3. **Juxtaposition concatenates in `>>`; `+` does not.** `>> "n=" n ¶`. `"a" + b` is a type error.
4. **Unary minus loses to juxtaposition:** `>> "x=" -n ¶` parses as subtraction → error. Write `(-n)`.
5. **A named function sees only its parameters.** Reading a file-level name inside it is a static error (`'x' is read from outside this function`); pass it in. That includes calling a lambda the file holds. Constants (`:=`) are global by definition. A lambda reads the scope it is written in and writes only the names it declares.
6. **`??` is pattern matching, never a boolean chain.** An arm is *operator + value* (`< 0 =>`, `90..100 =>`), subject implicit. Booleans go through `?` / `_?` / `_`.
7. **Booleans are `#1` / `#0`. There is no null.** Absence is `##_` (Unit).
8. **`==` never coerces; ordering does.** `"5" == 5` → `#0`, but `"5" > 4` → `#1` (numeric text in any of 69 digit scripts).
9. **`/` divides, `$/` splits.** `/` always gives a Float: `7 / 2` is `3.5`, and `6 / 2` prints `3` but is a Float. `/!` divides two Ints and gives an Int: an index, a range, a slice or a count needs it, `v[v$# /! 2]`.
10. **A variable never read is a warning.** Prefix `_` when deliberate: `_unused`, `@ _i:1..3`.
11. **`$>` with a named function takes NO parentheses.** `nums$> double` ✓ — `nums$> (double)` is a parse error, because `(` opens a lambda. `nums$> (x -> double(x))` ✓.
12. **`<~` on a parameter is written at the signature AND the call site**, and required in both: `bump(b<~)` → `bump(y<~)`. `bump(y)` is a semantic error. A `<~` slot needs a variable, never an expression.
13. **The last name of a destructuring pattern absorbs the remainder** (see §7). `(a,b,c) = (1,2,3,4,5)` gives `c = (3,4,5)`.
14. **Bracket shape is typed:** `[…]` destructures only arrays, `(…)` only tuples. `>>?` returns a **tuple** → `(H, W) = >>?`.
15. **`Int` is ±(2⁶³−1), fail-closed.** Overflow is a catchable `##Range` error, never a wrap, never a promotion to Float.

---

## 2. Types

| Type | Literal | `#?` symbol | Notes |
| --- | --- | --- | --- |
| Int | `42` | `###` | 64-bit integer ±(2⁶³−1); `/!` is its division, `/` leaves the type |
| Float | `3.14`, `1.0e10` | `##.` | IEEE-754 double; overflow → `inf` (a value, not an error); `==` exact; NaN false in every direction; prints as digits, never exponent |
| String | `"hi"`, `"Hi {name}"` | `##"` | interpolation works everywhere; escapes `\n \t \r \0 \\ \' \" \{ \}` (a Char takes the same), any other is an error — a backslash for grep or the shell is `\\`; no `\u{…}`: type the character, or `0x…` |
| Char | `'A'`, `'↑'`, `0x41`, `0b1010`, `0o17`, `0d99` | `##'` | a base-prefixed literal is a character code, in any range: `0x41` is `'A'`, `0xFF` is `'ÿ'`; its Int is `#|0x41|` |
| Bool | `#1` / `#0` | `##?` | `#0 < #1` |
| Array | `[1,2,3]` | `##]` | homogeneous by design |
| List | `#[1,"dos"]` | `##[` | an array holding >1 type. NOT a second type — `#?` reads it from the contents, so `json::decode` answers `##[` with no mark written |
| Tuple | `(10, 20)` | `##)` | immutable; `t[1]` |
| Dictionary | `#(name:"Ana", age:25)` | `##(` | `d.name`, `d["k"]`, mutable; `#()` is the empty one. Careful: `##()` with the closing paren is a named FUNCTION |
| Function / Lambda | `f(a){}` / `x -> x*2` | `##()` / `##->` | first-class; `count` = arity |
| Error | — | `##Kind` | the kind *is* the type symbol |
| Unit | — | `##_` | empty absorption, no-value |

Not values: ranges (`1..5`, loop headers only) and module aliases.
`x#?` → `(type_symbol, count, display)`. `#|"४२"|` → `42` (69 digit scripts, fail-safe:
returns the input unchanged on failure). Casts: `##.x` Float, `###x` Int (round),
`##!x` Int (truncate). Three doors, one per result: `0x|v|`, `0d|v|`, `0o|v|`, `0b|v|` give the
text in that base (`0d|'A'|` is `"0d65"`), the bare bars `|v|` the character (`|65|` and `|"0x41"|`
are `'A'`), and `#|v|` the number (`#|'A'|` is `65`); a code with no character is an error. Format: `#.2|x|` round, `#!2|x|` truncate,
`#,|x|` commas, `#^|x|` scientific.

---

## 3. Variables, scope, lifetime

```zymbol
x = 10            // mutable; assignment to a name visible outside updates it (no shadowing)
PI := 3.14        // constant; top-level ones are global and readable inside any function
_tmp = 1          // '_' prefix = exact block scope: invisible to inner AND outer blocks
\ x               // explicit destruction; use after this is a lifetime error
x += 5   x++      // also -= *= /= %= ^= --
```

Blocks (`?`, `@`, `!?`, …) are lexical scopes; a block-local dies at `}`. Functions are
frames. Auto-free releases a value right after its last use — invisible, never observable.

**Hot definition `°`** auto-initialises on first use to the neutral value of the operation
(`0`/`0.0` for `+= -=`, `1` for `*= /=`, `[]` for `$+`, `""` for juxtaposition):

```zymbol
@ item:[10,20,30] { °total += item }   // °x (prefix): anchors ABOVE the loop, survives it
>> total ¶                             // → 60
@ i:[1,2,3] { i° += 1 }                // x° (postfix): dies with the loop
```

---

## 4. I/O

```zymbol
>> "a=" a " b=" b ¶          // juxtaposition; postfix needs no parens, on a name or a literal:
                             //   >> "len=" arr$# ¶     >> [1,2]#? ¶     >> 42#?[1] ¶
>> "eq=" (a == b) ¶          // parenthesised expressions are single items
<< name                      // read
<< "Name: " name             // with prompt
<< ###(4) "n: " n            // typed input, re-prompts until valid:
                             //   ##. float | ##.(T,D) decimal | ###(N) int | ##"(N) text | ##' char
>< args                      // CLI args → string array
```

TUI: `@~ 500` sleep ms · `>>!` clear · `(H,W) = >>?` size (`(24,80)` with no tty) ·
`>>~ (row,col,BKS,fg,bg) > "text"` positioned/styled (any slot omissible: `>>~ (,,,196) > "red"`) ·
`>>~ (row,col)` with no `>` shows the terminal's cursor there until moved, `>>~ (0,0)` hides it ·
`<<| k` blocking key · `<<|? k` polling (`'\0'` if none) · `<<| k, m` also gives the modifiers
as an Int (Shift 1, Alt 2, Ctrl 4; never Shift on text: `'A'` has `m = 0`) · `>>| { }` alternate
screen + raw mode (errors without a tty; `<<|` needs it). Arrows arrive as `'↑' '↓' '←' '→'`;
Home End PgUp PgDn Del Shift+Tab as `'⇱' '⇲' '⇞' '⇟' '⌦' '⇤'`; F1–F12 as `'①'`–`'⑫'`;
Ctrl+letter as its control character (Ctrl+S is `0d19`); a window resize wakes `<<|` with `'⤢'`
(ask `>>?` again and redraw). Inside `>>|`
what is drawn shows at the next wait (`<<|`, `<<|?`, `<<`, `@~`) as one frame: write `@~ 0`
after drawing and before a long computation, or the screen appears only once it ends.

Shell: `out = <\ "ls {dir}" \>` (stdout+stderr, trailing `\n` stripped).
Sub-script: `out = </ ./sub.zy />`.

---

## 5. Control flow

```zymbol
? x > 100 { … } _? x > 0 { … } _ { … }      // braces always required
```

`??` match — seven pattern kinds, first match wins, `||` joins alternatives of any kinds:

```zymbol
g = ?? score {
    90..100 => 'A'            // range
    == 0 || < 0 => "none"     // comparison (< > <= >= == <>), or-chained
    weekdays => "wk"          // ident: scalar → equality, array variable → containment
    [1, 2] => "low"           // list: array subject → structural; scalar subject → containment
    ["run", _] => { … }       // structural with wildcard; block arm allowed
    _ => 'F'                  // wildcard
}
```

No binding patterns (`n => n * 2` is not implemented) — with one exception: an error
pattern, `##Parse(msg) => …`, matches an error of that kind and puts its message in
`msg`. It stands alone in its arm (not inside `||` or a list).

---

## 6. Loops — `@` is every loop; the header decides the kind

```zymbol
@ i:1..3 { }        // inclusive range        @ i:1..9:2 { }   // step
@ i:3..1:1 { }      // descending comes from the bounds; a negative step is a runtime error
@ f:fruits { }      // for-each               @ c:"hola" { }   // per character
@ n <= 64 { }       // while — Bool specifier, re-evaluated
@ 5 { }             // times — Int specifier, evaluated ONCE; ≤0 runs zero times
@ items$# { }       // any Int expression is a count
@ { }               // infinite
```

A specifier that is neither Int nor Bool (array, float) is a runtime error in all three
engines — there is no truthiness. `@!` break, `@>` continue. Labels: `@:outer i:1..4 { … @:outer! … @:outer> }`.
Both are checked statically: they need an enclosing loop, a label must resolve to an
**ancestor** (a sibling is an error), and a function/lambda body is a hard boundary.

Two warnings are normal here and neither is an error:

- `ambiguous lifetime for 'i'` — emitted when the body **assigns to its own iterator**
  (`@ i:1..3 { i = i + 1 }`): the loop and the body both write it, so a reader after the
  loop cannot tell which value it sees. A bare iterator that is only read does not warn.
- `range direction is decided at runtime` — emitted when a bound is not a literal
  (`1..MAX`): if the end turns out lower than the start the loop counts **down** instead
  of not running. Guard the empty case yourself.

---

## 7. Collections

```zymbol
a$#            length            a$+ v      append (returns new)     a$+[2] v   insert at 2
a$- v          remove first      a$-- v     remove all               a$-[1]     remove index
a$-[2..3]      remove range      a$-[2:2]   remove count-based       a$? v      contains
a$?? v         all indices       a$[1..3]   slice (both ends)        a$[1:2]    slice by count
a$^+  a$^-     sort asc/desc     a$^ (x,y -> x.f < y.f)              // comparator sort
a[2]$~ 99      the ONE update form. `a[2] = 99` does not exist, in any collection
               result used   → builds, original untouched:  b = a[2]$~ 99
               result thrown → modifies in place:            a[2]$~ 99
```

**Deep access / update — `>` navigates, and is the only form; `a[i][j]` is refused:**

```zymbol
m[2>3]              // scalar at row 2, col 3        m[row>col]   m[-1>-1]   m[(n)>(n)]
m[1>2]$~ 99         // deep functional update → new matrix
m[[2>3]]            // flat extraction → [6]         m[1>1 ; 2>3]        → [1, 6]
m[[1>1] ; [2>3]]    // structured → [[1], [6]]       m[[1>2..3]]  range on a step
```

**Destructuring** — the pattern's bracket shape is enforced, and the **last name absorbs
the remainder**, taking the container's shape, or `##_` when nothing is left:

```zymbol
(a, b, c) = (1,2,3,4,5)    // c = (3,4,5)      [a, b, c] = [1,2,3,4,5]   // c = [3,4,5]
(a, b, c) = (1,2)          // c = ##_          (a, b, c) = (1,2,3)       // c = 3  (scalar)
(a, b, *c) = (1,2,3)       // c = (3) — '*' forces a collection, always
[solo] = [1,2,3]           // solo = [1,2,3] — a single name absorbs too
#(name: n, age: y) = person // dictionary destructuring
```

The mark is part of the pattern as it is of the literal: a bare `(name: n) = person` is
refused, and `(a, b) = t` takes a tuple apart by position.

Strings share the `$` operators, plus: `s$~~["l":"L"]` replace all, `s$~~["l":"L":1]` first N,
`s$/ ','` split (char or substring), `s$* 3` repeat, `"x=" $++ n " y=" m` build.

---

## 8. Functions, lambdas, HOF

```zymbol
add(a, b) { <~ a + b }              // named; scope is isolated
double = x -> x * 2                 // lambda; captures scope BY VALUE at creation
sum2   = (a, b) -> a + b
thunk  = () -> 42
block  = x -> { ? x > 0 { <~ "pos" }  <~ "neg" }
effect = x -> { >> x ¶ }            // a block that ends without `<~` gives ##_, as a function does

work(p~)  { p = p * 2 }             // '~'  working copy — caller untouched
bump(b<~) { b = b + 100 }           // '<~' output parameter — writes back
bump(y<~)                           // mark required at the call site too (also m::f(x<~))
```

Use a tuple return when the values are new (`(v, next) = step(3)`); use `<~` parameters
when the caller already owns the variables. A named function used as a value captures
nothing: it sees only its parameters, however it is reached.

```zymbol
nums$> (x -> x * 2)          // map      | named fn: nums$> double  (NO parentheses)
nums$| (x -> x % 2 == 0)     // filter
nums$< (0, (acc,x) -> acc+x) // reduce (initial, lambda)
5 |> double |> inc           // pipe; explicit slot when not first: 10 |> add(_, 5)
```

`$>`/`$|`/`$<` chain directly: `nums$| (x -> x > 2)$> (x -> x * 10)$< (0, (a,x) -> a+x)`.

---

## 9. Errors

```zymbol
!? { v = 10 / 0 } :! ##Div { >> "div" ¶ } :! { >> _err ¶ } :> { >> "finally" ¶ }
```

`!?` try · `:!` catch (bare or typed) · `:>` finally · `_err` holds the caught error ·
`v$!` is-error · `v$!!` propagate to caller.

Kinds: `##Div` `##Index` `##Key` `##Range` (numeric limits) `##Type` `##Parse` `##IO`
`##Network` `##DB` `##Time` `##_`. Std-library environmental failures come back as **soft error values** to test
with `$!`, not as raised errors; type/arity mistakes raise.

---

## 10. Modules

One file, one closed block. Only imports, the export block, literal-initialised bindings
and function definitions may appear in a module body — any executable statement is **E013**.
A collection literal counts as a literal (`tabla = #(es: "hola", en: "hi")`), recursively;
anything that computes does not.

```zymbol
// lib.zy
# lib {
    <# ./dep => d              // imports first
    #> { add, PI, get, internal_fn => public_name, d::helper, d.CONST => TAU }
    PI    := 3.14              // exported constant (literal RHS)  → alias.PI
    count = 0                  // private state, persists across calls, never exported
    add(a, b) { <~ a + b }
    get() { <~ count }
}
```

```zymbol
<# ./lib => L        // relative: ./ ../ ; alias mandatory
<# std/math => M
>> L::add(2,3) ¶     // :: calls a function
>> L.PI ¶            // .  reads a constant
```

Module state identity is **per file path**: every alias and every importer shares one
state. Modules never see the importing script's constants. A dotted module name
(`# .sub_file`) is the convention for subdirectories. Translating a module = a re-export
layer (`_j::decode => decodificar`).

Stdlib (same module system, native): `std/math` (`sqrt exp ln log pow abs ceil floor round
min max sin cos tan asin acos atan atan2 sinh cosh tanh sigmoid`, `PI` `E`) · `std/random`
(`entero rango peso_f64 semilla`) · `std/json` (`decode decode_map encode`) · `std/io` (`read write
append exists delete list mkdir read_bytes write_bytes read_lines read_bytes_at` — bytes are a String of Chars `0x00`–`0xFF`; a file of any size goes by parts, `(lines, next) = io::read_lines(path, next, n)` until `next` is `-1`) · `std/net` (`get post post_json head timeout request request_bytes` — `request(method, url[, headers[, body[, s]]])` gives `#(status, headers, body)` whatever the status) · `std/db`
(`connect exec query query_one query_value tx begin commit rollback …`) · `std/term`
(`width pad_left pad_right center truncate` — **display columns**, not graphemes: CJK and
most emoji are 2 columns, so lay TUI out with `t::width`, never `$#`) · `std/time`
(`now today parts of format add diff`) · `std/text` (`upper lower fold` — Unicode case with no
locale; `upper`/`lower` may change the length, `ß` → `SS`; `fold` keeps it, for comparing ·
`graphemes(s)` — an Array of the grapheme clusters: `$#` counts code points, not letters ·
`utf8(s)` — the UTF-8 bytes, a String of Chars `0x00`–`0xFF`; `from_utf8(b)` back, a soft `##IO`
when they are not UTF-8) ·
`std/bits` (`and or xor shl shr not to_le to_be from_le from_be signed` — the bits of a
non-negative Int up to 2⁶³ − 1, a Char taken as its code; `not(n, w)` and `signed(n, w)` take
a width; `to_le(n, k)` writes `k` bytes, 1 to 8). `std/mem` (`available reserve used total` —
bytes, read live; a soft `##IO` in the browser) · `std/proc` (`start(name, cmd, args)` leaves
another program running, `write(name, bytes)`, `read(name, ms)` gives what came within `ms`
or `""`, `read_err`, `close_input`, `wait(name, ms)` its status or `##_`, `stop(name)` — the
name is the handle, it ends with the program; not in the browser) · `std/web` (a web service:
`listen(name, address, port)` gives the port, `next(name, ms)` the next request
`#(id, method, path, query, headers, body, target, client)` or `##_`, `reply(name, r, status, text[, headers])`,
`reply_json`, `reply_bytes`, `body_bytes(name, r)`, `close(name)` — no routes and no callbacks:
ask in a loop; not in the browser).

`std/time`: an instant is **milliseconds** since the epoch, always UTC; a date is a
*reading* of one, so every function takes an optional trailing zone — `"UTC"` (default),
`"local"`, or `"+1000"`/`"-0400"`. `of(y, m, d [, h, mi, s])` builds one, `parts` reads one
into a dictionary (`year month day hour minute second millisecond weekday offset`, weekday
1 = Monday), `format` renders POSIX codes (`%Y %m %d %H %M %S %L %j %u %z %F %T %%`) in
**ASCII digits whatever the numeral mode** — a localized date is built from `parts` instead.
`add`/`diff` take a unit in full (`millisecond second minute hour day week month year`).
**`diff(a, b)` is `a - b`**, so the earlier instant first gives a *negative* answer —
`diff(of(2026,1,1), of(2026,3,1), "day")` → `-59`, and swapping them → `59`. Beyond that:
below a day it is duration, from a day up it is calendar, so a month lands on the same day
of the month (clamped: 31 Jan + 1 month = 28 Feb) and a day across a daylight-saving change
is still a day. A date that does not exist is a soft `##Time`, not a crash.

---

## 11. Numeral modes

`#०९#` switches the digit script used for **output** process-wide (69 scripts: Devanagari,
Arabic-Indic, Thai, pIqaD, …); `#09#` restores ASCII. It affects printed digits and
booleans (`#१` / `#०`), not arithmetic. A function that switches must hand ASCII back
before returning.

---

## 12. Safeguards for generated code

Properties you can rely on when writing Zymbol you will not run yourself — each
verified in all three engines. Full treatment, with the probes and the gaps that
are still open: `AGENTIC.md`.

- **Importing executes nothing.** A module body admits only imports, `#>`,
  literal-initialised bindings and function definitions; anything that computes
  is **E013**, before a statement runs. Omitting `#>` is **E014** — nothing is
  exported by accident.
- **The reachable program is static.** No dynamic import (a `<#` path is a
  literal and must precede every statement), `</ p />` takes the path literally,
  and there is **no `eval`**. Read the entry file, follow `<#`, and you have read
  everything that can run.
- **The effect surface is a closed lexical list**: `std/io` `std/net` `std/db` `std/proc` `std/web`
  `std/time` `std/random` `std/mem`, `<\ \>`, `</ />`, `<<`, `><`. Nothing else reaches
  outside the process.
- **Mutation is declared twice.** `<~` at the signature *and* at every call site,
  each an error without the other — so a call says what it changes without
  opening the function. `~` is a working copy; unmarked is by value.
- **Writes do not escape a call.** No references, no aliasing (`Rc` + copy-on-write
  is invisible). No read-side door either: a named function sees only its
  parameters, and a file-level name read inside it is refused statically —
  constants (`:=`) are the one exception, global by definition.
- **A module owns its environment.** Its mutable bindings cannot be exported
  (`E005`); only constants and functions leave, so module state is reachable
  only through that module's own functions. Identity is the file path: every
  alias and importer shares that one environment.
- **Lifetime is explicit or invisible**: `_x` is strictly block-local (error from
  inner *and* outer), `\ x` destroys and a later use aborts, `:=` cannot be
  reassigned, auto-free is required to be unobservable.
- **Loud where models go wrong**: no coercion in `==`, no silent overflow, arity
  checked statically, an unmatched `??` aborts, an unread variable warns,
  `m[i][j]` is refused by name.
- **A condition is a Bool and nothing else.** There is no truthiness anywhere:
  `? x { }` with `x` an Int, a String or a collection is refused before running
  when its type is known, and through a parameter it is a catchable `##Type` at run time —
  before either block runs. The same holds for the loop specifier, `&&` `||` `!`,
  a `$|` predicate and a `$^` comparator. Ask what is meant: `? xs$# > 0 { }`.

Not guaranteed — do not assume these:

- **Capabilities only when asked.** Nothing restricts a program unless it is run with
  `zymbol run --deny net,shell,…`, which refuses it before any of it runs
  (`zymbol check --effects` lists what it uses). In `<\ \>` the text you write is the
  command and every value is one quoted word (v0.0.11): never put quotes around a value
  yourself — `<\ "test -f " ruta \>`, not `<\ "test -f '" ruta "'" \>`.
- **No termination bound unless asked.** A tail recursion and `@ { }` run until
  something stops them — `zymbol run --timeout 10` does, after 10 s of wall-clock time,
  with status 124 that `!?` cannot catch. **A recursion that is not a tail call stops at
  10 000 active calls** with a `##Depth` error that `!?` catches (v0.0.11). **Memory is
  always watched** (v0.0.12): a program that would leave the system without its reserve
  meets a `##Memory` that `!?` catches; `--max-memory 2GiB` sets a limit of its own.
- **`check` does not catch everything it looks like it should**: a non-exhaustive `??`
  is runtime-only, and a use after `\` is an error only when it runs — `check` warns where
  every path to the read goes through the `\` (v0.0.11), and says nothing where the `\`
  is in a branch that may not run.

---

## 13. Reference program

```zymbol
<# std/math => M

MAX := 20

classify(n) {
    ? n % 15 == 0 { <~ "FizzBuzz" }
    _? n % 3 == 0 { <~ "Fizz" }
    _? n % 5 == 0 { <~ "Buzz" }
    <~ n
}

tally(hits<~, label) {
    ? label == "Fizz" { hits = hits + 1 }
}

fizz = 0
@ _i:1..MAX {                   // '_i': iterator not needed after the loop
    label = classify(_i)
    tally(fizz<~, label)
    >> label " "
}
>> ¶
>> "fizz=" fizz " root=" M::sqrt(2.0) ¶

nums = [3, 1, 4, 1, 5]
>> (nums$^+) " " (nums$> (x -> x * 2)) " " (nums$< (0, (a,x) -> a + x)) ¶

!? {
    _v = nums[99]
} :! ##Index {
    >> "out of range" ¶
}
```
