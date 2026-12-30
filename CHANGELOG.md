# Changelog

All notable changes to Zymbol-Lang are documented here.

Format: [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)  
Versioning: [Semantic Versioning](https://semver.org/) (pre-1.0 series)

---

## [Unreleased] — 0.0.13

**What can break a program from v0.0.12**: `/` between two Ints gives a Float, and `/!` is the
integer division; `#.N` and `#!N` read the digits as written; an error in `:>` no longer replaces
the one already leaving; a sum past ±(2⁵³ − 1) is an Int and no longer a `##Range`; an output argument is
marked `<~` also when the function comes through a layer that re-exports it; and four forms nobody
should miss are refused: a `_name` read in a block inside its own, also when an earlier block used the name; a function that calls a lambda held in a variable of the file; `[, b] = t`, `:! ## Index` written apart, and a name that does not exist inside
`s $/ name` or an argument of `|>`, which failed only when the line ran.
`IMPL_V0013.md` has the table with the form that replaces each one.

### Added

- **`/!`, integer division**: `10 /! 3` is `3`. Two Ints, an Int, cut toward zero, exact; `%` is
  what it leaves over. A Float operand is a `##Type`. Its compound is `/!=` (D-02, D-11, D-14).
- **`std/bits` works on 64-bit words**: `to_le`, `to_be`, `from_le` and `from_be` take up to 8 bytes,
  `not` and `signed` a width of up to 63 (D-17).

- **`std/proc`** starts another program and talks to it while it runs: `start`, `write`, `read` with
  a limit of time, `read_err`, `close_input`, `wait` and `stop`. It ends with the program, and is the
  effect `shell`. Not in the browser (D-32 of v0.0.12; `zymbol-design/PROCESSES.md`).
- **`std/web`**, a web service: `listen`, `next` with a limit of time, `reply`, `reply_json`,
  `reply_bytes`, `body_bytes` and `close`. The program asks for each request and answers it; what is
  not a request the server answers by itself, with up to 100,000 connections open. The effect `net`; not
  in the browser (D-04, D-12, D-13, D-20 to D-23; `zymbol-design/WEB_SERVICES.md`).
- **`net::request`** and **`net::request_bytes`**: any method, and any answer with its status, its
  headers and its body, in every engine (D-05, D-24).

### Changed

- **A function of `std/` called with the wrong types is `##Type` in every module**; it was `##_` in
  `std/io`, `std/json`, `std/net`, `std/random`, `std/term` and `std/time`. `random::entero(5, 1)` and
  `random::rango(0)` are `##Range` (D-15).
- **An Int goes to ±(2⁶³ − 1)**, from ±(2⁵³ − 1), exact in every engine, the browser's included. Past
  it is `##Range`, as before. So `std/json` reads and writes 64-bit integers exactly, where
  `1234567890123456789` was read `1234567890123456800`, and a `BIGINT` column is an Int, where a
  large one was a String (D-03).
- **An Int and a Float are compared exactly**, without rounding the Int: `9007199254740993 ==
  9007199254740992.0` is `#0` (D-16).
- **A Float whose two shortest texts are equally near is written with the even one**, as in Python:
  `1250000000000003.25` prints `1250000000000003.2` in the Rust engines too (D-19, GLB-165).
- **`/` always gives a Float**: `10 / 3` is `3.3333333333333335`, and `6 / 2` is a Float that prints
  `3`. The checker names `/!` when the result reaches an index, a range or a count (D-01).
- **`#.N|x|` rounds the digits as written**, a half away from zero: `#.2|1.005|` is `1.01`. `#^.N`
  rounds the same way, and `#!N` cuts the same digits: `#!2|0.29|` is `0.29` (D-06, D-08, D-09).
- **A function does not call a lambda held in a variable of the file**: it takes it as a parameter.
  `xs$> double` and `v |> double` were refused inside a function, and `double(v)` ran (GLB-209).
- **`$-` and `$--` chain, as `$+` does**: `a$- 1$- 2` takes out a 1 and a 2, and `a$- 1$#` counts what
  is left. The value took the next `$` with it, which was an error when it ran, or was silent:
  `a$- 1#?` took out nothing (GLB-207).
- **So do `$?`, `$??`, `$/` and `$*`**: `s$/ ","$#` counts the pieces and `"ab"$* 2$- "a"` works on the
  repeated text, with no parentheses. A value with a `$` of its own is now written in them:
  `"="$* (title$#)` (GLB-207).
- **A function has its own `_x`**, also when the file has another, and may take it as a parameter:
  the Rust engines refused `f(_x) { <~ _x }` in any program (GLB-208).
- **In a `:>`, what was already leaving leaves**: an error, a return or a jump written in it no
  longer replaces the first one (D-07, D-10).

### Fixed

- **`zymbol fmt` no longer moves a comment**: it stays between the two pieces of code it was
  between, behind a `¶` or a `}`, in front of a statement, inside a table or an export block. The
  safety gate now compares code and comments as one sequence (GLB-176).
- `zymbol fmt` puts the blank line before a function above the comments that explain it, and not
  between (GLB-177); formats `x#?[1]`, `m[[1, 2]]` and `s = 1 + 2 3 * 4`, which it refused
  (GLB-178); and keeps the digits of `#.२|x|`, a line break written in the text of a `<<`, the blanks
  of `</ a.zy   b />` and the byte order mark.
- **The mark `<~` was refused on a function that comes through a layer that re-exports it**, and nothing
  was said when it was missing. It is required there too now, as at any other call, in every engine;
  and the browser counts the arguments of such a function, which it did not (GLB-180).
- On Windows, `--timeout` wrote the "SUCCESS: …" of `taskkill` among the program's output when a
  `<\ \>` was running (GLB-175).
- `t$+ x` on a text copied the whole text every time in the register VM (ZYVM-035).
- **The same program answered in different ways in the four engines**, or was taken by one and refused by
  another. Five suites that make their own programs (`zyquality/grammar/`) found these, most of them in
  v0.0.12 too:
  - **In the tree-walker, a function or a lambda given to a module called the module's function of the same
    name**, with no error, and a lambda that left its module did not find the module's functions (ZYTW-024).
  - **The register VM computed with the type a variable had before**: after `m = 1.5  m = f(9007199254740993)`,
    `m * 1` lost the last digit, and after `m = "ab"  m = f([1, 2, 3])`, `m$[1..2]` was refused (GLB-194).
  - A constant that is computed, `K := 5 + 5`, was undefined inside a function in the VM (GLB-195).
  - After a `!?` inside a `:!`, `_err` was `##_` in the VM (GLB-196); a `<~` in a `:>` did not end it (GLB-197).
  - `x$!!` inside an expression did not leave the function until the expression was finished, in the
    tree-walker: `x$!! + 1` failed adding (ZYTW-023).
  - A function read as a value took names from where it was read, and in the VM one that names a constant was
    not equal to itself (GLB-200). One of a module worked on a copy of the module's state in both
    tree-walkers (GLB-201).
  - `[, b] = [1, 2]` was read as `[b] = [1, 2]` (GLB-193), `v$+[1] 5$+[1] 6` put the 6 into the 5 (GLB-202), and
    `t$- v` was refused on a tuple in the VM (ZYVM-042).
  - The checker refused right programs, having forgotten what a block had assigned (GLB-190) or taking a
    variable of the function for the file's function (GLB-192), and looked at nothing inside some operations (GLB-191).
  - Every operation works out all its parts, from left to right, before it says that one does not fit (GLB-203).
  - A `_name` could be reached from an inner block if an earlier block of the file had used the name (GLB-204).
  - In the browser: an unknown character was dropped, so `>> 3 $ 4` wrote `34` (ZYJS-098); one `}` too many ended
    the program in silence (ZYJS-091); `0x||65| |` ran (GLB-205); `(m[1])$~ 9` did not (GLB-206); `@n { }` had no end (ZYJS-093); and `v |> f(_)#?` was taken (GLB-188).
- In the browser's tree-walker, removing the keys of a dictionary, oldest first, is linear (ZYJS-087).
- **Editing copied the whole collection, or the whole text, on every turn of a loop** in eight ordinary
  forms: a list inside a dictionary or another list (`d.a$+ v`, `m[1]$+ v`, `d.t$++ "a"`; ZYVM-036,
  ZYJS-083), `s$++ x`, `s = "{s}x"` and `s$-[-1]` on a text (ZYVM-037, ZYTW-020, GLB-181), several
  appends in one line (`a = a$+ x$+ y`; GLB-182), and, in the register VM, any edit of a module's state
  after reading an element of it (`push(X[-1] + 1)`; ZYVM-038). 16,000 turns of `d.a$+ i` asked for
  6.1 GB; they ask for 4.4 MB.
- **Removing a key of a dictionary moved every key after it** in the Rust engines: 64,000 keys, oldest first, took
  10.9 s and take 0.04 s (GLB-183). In `zymbol_vm.js`, asking for the oldest key walked over the ones removed (ZYJS-089).
- **A loop that looks at the first element and leaves prepared all of them** (GLB-186); after an error caught by `!?` the
  next edit copied the collection (ZYVM-039); `m[1]$~ (m[1]$+ a$+ b)` copied `m[1]` (ZYVM-040); `t$-[i:n]` counted the
  characters of the text each time (ZYVM-041); and in the browser's tree-walker, `m[1>i]$~ c` on a text and an edit after a
  loop copied (ZYJS-086, ZYJS-088).
- **The error for a key that is not there names the first twenty** keys and how many more there are (GLB-185).
- `y = v#?[1]`, `y = v$[2..3][1]` and `y = v$-[1][1]` were refused outside `>>` in the Rust engines (GLB-184).
- In the tree-walker, `m[1>2]` on a text inside a collection gave a text and not a character, so `m[1>2] == 'b'` was false
  (ZYTW-021), and `@ (a, b):f()` called `f` twice (ZYTW-022).
- `x$++ 7 8` on a value of unknown type made the checker take `x` for a text, and refuse what came after (GLB-187).
- Bytes to text and text to bytes, in every function that takes or gives bytes, no longer go one
  character at a time.
- In the browser's tree-walker, `d$? k`, `s$~~[…]`, `io::read_lines` and `io::read_bytes_at` walked the
  whole value on each call (ZYJS-084).
- A `>>` without `¶` ran into a next line starting with `!?`, `\`, `@!`, `@>`, `><`, a constant or a
  numeral mode (GLB-161).
- `net::get` and `post` refused an answer of more than 10 MiB in the Rust engines; in the browser, one
  that is not UTF-8 came with its bytes replaced, and a 404 had other words (GLB-166).
- In the browser, a `<<`, a `@~`, a key or a request inside the comparator of `$^`, or inside what `$/`
  with `$>`, `$|` or `$<` calls, ended the program with «not yet»; and a long sort could not be
  stopped (GAP-VMJS-001, D-27).
- `t == ##]` was refused naming a `#`. The error says that the symbols `#?` answers with are text, and how
  to compare them (IDEA-TET-007, D-28).
- After a redirection, `net::get` could fail with `Peer disconnected` (GLB-167).
- In the Rust engines, an address with letters past ASCII was sent as it was written, which a server
  may refuse, and one with a space was a `##Network`. In the browser, a line break in an address
  disappeared without a word. Every engine sends the same now (GLB-170).
- In the Rust engines, a machine whose name is not ASCII could not be asked: `http://españa.example`
  was a `##Network`. It is asked by the name the network knows, `xn--espaa-rta.example`, as in the
  browser (GLB-171).
- **A redirected `PUT` or `DELETE` was made as a `GET`** in the Rust engines, and its answer given as if it
  were the one asked for. A redirection is now followed by the browser's rules in every engine: only a `POST`
  becomes a `GET`, and only by 301, 302 or 303; 307 and 308 keep the method and the body, where they failed;
  up to 20 are followed and not 10; a `Location` of `//other/z` goes to the other machine; `Authorization`
  goes with a redirection to the same machine and to no other (GLB-172).
- In the browser, a Float went through JSON as an Int: `encode([1.0])` gave `[1]`, and `decode("1.0")`
  an Int (ZYJS-079). `#,|"12abc"|` gave `12`, and `###0.49999999999999994`, `1` (ZYJS-080).
- `unused variable` mixed up a function's names with the file's: it reported a variable the program
  reads when a parameter had its name, and said nothing of a function's own variable that nobody
  reads when the file had one of that name (GLB-168).
- Nothing was checked inside a lambda called where it is written: `(b -> x + b)(a)` in a function read
  the file's `x` in the register VM, and is refused now, as in any other lambda (GLB-169).
- In the browser, a lambda called where it is written was only called inside `>>`: `r = (b -> b + 1)(5)`
  gave the text `<lambd/1>5` (ZYJS-082). And a function could not name an iterator like a variable of
  the file (ZYJS-081).
- In the browser, the calls between the functions of a module are checked before anything runs, as in a script
  (ZYJS-105), and a function that reads or writes the module's `_x` is refused, where the write was lost (ZYJS-104).

## [0.0.12] — 2026-12-24

The first release announced as a **public alpha**: the language is in use in the applications
its author writes with it, and its syntax and its library can still change between versions.
"Alpha" is a label and not part of the version, which is `0.0.12`. Its theme is **the terminal
and text**: whole frames inside `>>|`, the modifiers and the keys that never arrived, the
cursor, a resized window; `std/text`, bytes as Chars, and one form per direction between a
character, its code and its digits. Outside the theme, a program can no longer take its host
down by memory.

**What can break a program from v0.0.11** (each run in both versions): `##'n` and `##!` on a
Char are refused; `#|'7'|` is `55` and not `7`; `0x|'A'|` is `0x41` and not `0x0041`, and
`0d|'A'|` `0d65` and not `0d0065`; an unknown escape in a String is an error; `$^+` and `$^-`
refuse elements with no order between them instead of returning them untouched; and a numeric
cast of what is known to be a text, `###"hello"`, is refused before the program runs. Each is
below, with the form that replaces it.

Each entry names what it comes from: `D-…` is a decision of `ROADMAP_V0012_ES.md`; `GLB-…`,
`ZYTW-…`, `ZYVM-…` and `ZYJS-…` are findings in `ZyDDT/HALLAZGOS/`; the others are in the
`HALLAZGOS.md` of the application that found them. `IMPL_V0012.md` is the account of the
release.

### Known issues

What is still open at this tag is listed in one place,
[`ZyDDT/PENDIENTES.md`](https://github.com/zymbol-lang/ZyDDT/blob/v0.0.12/PENDIENTES.md)
(in Spanish), each row pointing at the record it comes from.

### Changed

- **`..` binds looser than arithmetic.** Each end of a range, and its step, is a whole
  addition: `@ i:r1 + 1..r2 - 1 { … }` runs from `r1 + 1` to `r2 - 1`. The two Rust engines
  read it as `r1 + (1..r2) - 1` and refused it — inside a for-each loop — with *"ranges can
  only be used in for-each loops"*, while the browser engines read it as written. `..` still
  binds tighter than comparison, and a range is still only an iterable (BUG-ZYE-009, decided
  by the author on 2026-12-07).
- `zymbol --version` names the release stage: `zymbol 0.0.12 (alpha)`. The stage is a
  label, not part of the version: as `0.0.12-alpha`, no existing `.zyp` would run, since a
  pre-release satisfies no `engine = ">=…"` requirement that does not name it (D-01).
- **Texts and characters sort by code point in every engine**, on every machine. The
  browser's tree-walker (`zymbol.js`) sorted `$^+`/`$^-` by the browser's language —
  `["b", "A", "a", "B"]` was `[a, A, b, B]` there and `[A, B, a, b]` everywhere else — and
  compared texts with `<` by UTF-16 code unit, so `"😀" < "～"` was `#1` (D-05; BUG-TET-001,
  ZYJS-073).
- **Inside `>>|`, the screen shows whole frames.** What a program draws (`>>`, `¶`, `>>!`,
  `>>~`) is kept, and reaches the screen when the program waits (`<<|`, `<<|?`, `<<`, `@~`)
  or leaves the block, in one write wrapped in synchronized update (`ESC[?2026h` …
  `ESC[?2026l`). A redraw is no longer seen while it is drawn. `@~ 0` shows the frame now,
  for a program that draws and then computes without waiting. GO and Chaturanga write it
  before their engines think. In all four engines: the playground draws on an offscreen
  canvas, because the browser painted the visible one every 16 ms while a program was still
  computing (D-09; GAP-ZYE-015).
- **Writing a byte of a buffer is linear in the Rust engines** (D-26, B-2). `b[i]$~ v` on a
  String copied the whole text for each byte — 16 000 bytes took 0.6 s and allocated 2.59 GB.
  When nothing else holds the text and the new character has the old one's width in UTF-8,
  both engines now write it where it is: 25 ms and 46 ms. A write that changes the width
  still copies. The browser engines copied every time too, and are linear since the same
  day (ZYJS-076): zyjs writes the characters its variable owns, and the browser VM keeps a
  text being written as a tree of pieces whose root is the text — 1 000 000 bytes written
  and read in 0.86 s; reading `b[i]` there walked the text from the start, and no longer
  does. Building the buffer a character at a time, `b = b 0x80`, was quadratic in the VM
  (ZYVM-034: appending a `Char` copied the text) and in zyjs (ZYJS-077: juxtaposition
  joined its parts with a copy of the whole text).
- **Three doors, one per result** (D-25). The four base prefixes give the text in that base,
  `0d` like its siblings: `0d|'A'|` is `"0d65"`. The bare bars give the character:
  `|65|`, `|"0d65"|` and `|"0x41"|` are `'A'`. `#|…|` gives the number, and a character is
  its code: `#|'A'|` is `65`, `#|"0x41"|` is `65`. Each takes a Char, an Int, or a text in any
  base — the text may carry a sign and any of the four prefixes, so `0d|"0b01000001"|` is
  `"0d65"`. A code with no character is `##Range`, a text past the integer range `##Range`,
  digits not of the base `##Parse`, a Float `##Type`. They replace `##'n` and `##!c`, which
  did the same job and looked nothing like the base forms beside them, and D-24, which had
  made `0d` alone give a number. **`#|c|` on a digit changed meaning**: `#|'7'|` was `7`
  (GAP-ZYB-012) and is `55`; the digit's value is the text's, `#|"{c}"|`. A base door also
  reads a text with another base's prefix right, where it used to strip it and read the
  digits in its own: `0x|"0d65"|` was `'e'`.
- **`0x|…|`, `0o|…|` and `0b|…|` never write fewer digits than a byte** (D-23). A byte is
  a Char from `0x00` to `0xFF`, and its literal already takes that form in every base; the
  conversion back now takes it too: `0x|'A'|` is `0x41`, `0o|'A'|` `0o101`, `0b|'A'|`
  `0b01000001`, so the 256 bytes line up in a column; `0d|'A'|` writes `0d65`, unpadded. A larger value takes the digits it
  needs (`0x|'€'|` is `0x20AC`). It was `0x0041` and `0d0065`, the width of a code point,
  with `0b1000001` and `0o101` not padded at all — and the bytes of `é` printed as
  `0x00C3 0x00A9`. The same for a Char and an Int, and the sign stays in front:
  `0x|(0 - 1)|` is `-0x01`.
- `$^+`/`$^-` do not read a numeric text as a number: `["10", "9", "100"]$^+` is
  `[10, 100, 9]`. The numeric reading of `<` is not a total order mixed with other texts
  (`"2" < "10"`, `"10" < "1a"`, `"1a" < "2"`). Convert first to sort numbers (D-07).
- **One set of escapes for a String and a Char, and any other is an error** (D-30, C-1 of
  `zymbol-design/CHARACTERS.md`): `\n \t \r \0 \\ \' \" \{ \}`, in both. A String used to
  drop the backslash of an escape it did not know without a word — `"\s"` was `"s"` — and
  of the eleven such escapes in the workspace's sources, nine meant to keep it for another
  program: ZyAudit's `grep -c '^\s*//'` reached grep as `^s*//` and missed every comment
  with indentation (`ZyAudit/HALLAZGOS_ES.md` BUG-005), and ZyDDT's `expr 6 \* 7` reached
  the shell as an unquoted `*`. Now `invalid escape sequence: '\s'`, with a help that says a
  backslash is written `\\`. `"\0"` is the character of code 0, as `'\0'` always was — it
  was the text `"0"`, and nothing wrote it. A Char takes `\"`, `\{` and `\}` too. There is
  still no `\u{…}`, on purpose: an escape is never a way to write a character, which is
  typed as it is or written by its code. `zymbol fmt` writes the character of code 0 back
  as `\0`. **Breaking** for a program with an unknown escape in a String; none in the corpus.
  `zyquality/corpus/i18n/matematicas/db.zy` is corrected by hand: its shell `'\''` lost the
  backslash too, and `\'` *is* an escape, so `test_database.zy` inserted no row while
  printing that it had inserted three.

### Removed

- **`##'n` and `##!` on a `Char`** (D-24). The cast from a code to its character (GLB-109,
  v0.0.10) and the code of a character through the truncating cast (v0.0.8) are refused
  before a program runs, with a help line: *a code becomes its character with `|n|`, and a
  character its code with `#|c|`*. `##!` keeps truncating a Float, and `<< ##' "…" c` still
  reads one character. Every use in the corpus, ZyDDT, ZyBF, ZyEdit, ZyTetris, ZyBank, GoL,
  GO and Zofía was moved to `|n|` and `#|c|` (D-25).
- The `.zyb` bytecode file is dismissed (D-06): it would save 1–15 ms over `zymbol run`,
  and `zymbol build --release` already ships the bytecode. See `ROADMAP.md`.

### Added

- **A file of any size is read by parts** (D-36, decided by the author on 2026-12-17;
  GAP-ZET-002). `io::read_lines(path, from, count)` reads up to `count` lines from the byte
  `from` and answers `(lines, next)`: each line without its `\n` or `\r\n`, and the byte the
  next one starts at, `-1` once the file has ended. `io::read_bytes_at(path, from, count)` does
  the same with bytes, one Char each, as `read_bytes`. The position is a number the program
  keeps: nothing stays open between two calls, and what a call holds is bounded by its count.
  A column of a 4 GiB CSV was summed inside a cgroup of 256 MiB with a peak of 11 MiB, in both
  Rust engines, as Python summed it; `io::read` of the same file needs 4 GiB, and cutting it
  into lines with `$/` 18–20. In all four engines; a position under 0 or a count under 1 is
  a `##Range`, a line that is not UTF-8 the soft `##IO` of `read`.
- **A program can no longer take its host down by memory** (D-35, decided by the author on
  2026-12-15; `zymbol-design/MEMORY_LIMITS.md`). A program that grew without end took every
  byte of RAM and swap of the machine — on a Raspberry Pi, `arr = arr$+ i` in `@ { }`
  rebooted it within two minutes — and a failed allocation aborted with Rust's words and
  status 134, which `!?` could not catch. Now the allocator reads what the system can still
  give (`MemAvailable` on Linux, `GlobalMemoryStatusEx` on Windows,
  `kern.memorystatus_level` on macOS, and a cgroup v2, `ulimit -v`/`-d` and a Windows job as
  the process's own wall) every 16 MiB asked for and before any larger request. A growth that would leave
  the system under its **reserve** — by default max(256 MiB, 10 % of the RAM) — raises
  **`##Memory`**, which `!?` catches; a large request is taken as a step of a doubling
  growth, so the error comes while there is room to handle it, and `$*` is refused before
  anything is built. What cannot be foreseen stops with `error: out of memory: … — stopped`
  and status 1. Measured: the four probes that aborted (or rebooted the Pi) now end in a
  caught `##Memory` in both Rust engines; the browser engines report their own engine's
  refusal (`RangeError`) as `##Memory` too — `zymbol_vm.js` used to crash the whole run.
  Cost, in instructions counted by callgrind: within ±0.5 % in the VM and +0.7–0.8 % in the
  tree-walker on `zyquality/bench/`.
- **`--max-memory SIZE`** and **`/etc/zymbol/zymbol.toml`** (`%ProgramData%\Zymbol\zymbol.toml`):
  the administrator decides the `reserve`, `reserve_min`, whether `swap` counts and a `max`;
  the user's file, `ZYMBOL_MEMORY_*` and the flag can only tighten them. A file that cannot
  be read stops `zymbol` with status 2 before anything runs. Only swap on disk counts: zram
  is compressed RAM, and counting it let a Raspberry Pi fall to 31 MiB of RAM while the guard
  still saw 700 MiB free. The executables `zymbol build` writes install the same guard.
- **`std/mem`** — `available`, `reserve`, `used`, `total`: bytes, read live, the numbers the
  guard decides with, so a program can wait, free or end something else before it is
  stopped. A new effect, `mem` (`check --effects`, `--deny mem`). In the browser each is a
  soft `##IO`: a page cannot read the system's memory.
- **`std/bits`** (D-28; BYTES.md B-4 and B-5). `and`, `or`, `xor`, `shl`, `shr` and
  `not(n, width)` on the bits of a non-negative Int up to 2⁵³ − 1 — a Char is its code — and
  words of 1 to 6 bytes: `to_le(n, k)` and `to_be(n, k)` write a String of `k` Chars
  `0x00`–`0xFF`, `from_le(s)` and `from_be(s)` read it back, and `signed(n, width)` reads two's
  complement. A `shl` past the range is an overflow; every other refusal is `##Range`, or
  `##Type` for an argument of the wrong type. Python's `int` is the oracle, in ZyDDT.
- **`Char $* n`** in every engine (D-27; B-3): a Char repeats as the one-character text it
  is, so `0x00 $* n` is a buffer of `n` bytes. zyjs refused it; the other three took it. The
  refusal of anything else says `$* requires a string or char` and is a `##Type` in every
  engine — the tree-walker answered `##_`.
- **`std/io`: `read_bytes` and `write_bytes`** (D-22; GAP-ZYE-006). A file that is not UTF-8
  — a Latin-1 text, a binary, a log with a broken line — can be read and written back as it
  was. `read_bytes(path)` gives a String with one Char per byte, `0x00`–`0xFF`, and
  `write_bytes(path, bytes)` writes each back as that byte; a Char past `0xFF` is a
  `##Range` and the file is not touched. No bytes type: a byte is the Char of its code, as
  `0x01` and `|n|` write one — the way ZyBF's tape was settled (GLB-109). `read`
  still fails closed on bytes that are not UTF-8. In the playground the per-run file system
  holds either a text or bytes, and `read` of bytes that are not UTF-8 fails as in Rust.
- **The editor warns about two names that look the same** (D-21; GAP-TET-004). The Latin
  `a` and the Cyrillic `а` are two valid names and two variables; when two names of one
  file have the same confusable skeleton (UTS #39) and are not the same name, the language
  server and the playground's problems panel name the later one with the earlier:
  `'а' looks like 'a' (line 1), a different name: it has U+0430 where 'a' has U+0061`. A
  name after `::` or `.` is left out. `zymbol check` and `run` say nothing, as decided for
  look-alike characters on 2026-09-25. The server uses the `unicode-security` crate
  (Unicode 18); the playground a table generated from the same `confusables.txt`
  (`web/src/zymbol/skeleton.js`), held to the server on 3000 names by
  `web/tests/test_lookalike.mjs`. Both hints now place their warning on a name typed
  decomposed — since D-20 the server lost it.
- **Names are read in NFC** (D-20; GAP-TET-003). A name typed composed and the same name
  typed decomposed — `й` as U+0439 and as U+0438 U+0306 — are one name in all four
  engines, in every place a name is read: identifiers, hot names, labels, `{…}` inside a
  string, error kinds, module aliases. `zymbol check` used to report the first as unused
  and the second as undefined. Canonical equivalence only: `ﬁ` and `fi` stay different.
  Strings and module paths keep what was written. `zymbol fmt` writes each name the way
  the source spells it. Rust uses the `unicode-normalization` crate (Unicode 18); the
  browser engines a table generated from the same version (`web/src/zymbol/normalize.js`),
  which passes all of `NormalizationTest.txt` and is held to the Rust lexer on 4 000 names
  by `web/tests/test_normalize.mjs`.
- **zyjs, zymbol_vm.js: `std/term` measures with `unicode-width`'s own rule** (ZYJS-075). The browser
  engines summed a hand-made subset of ranges code point by code point: a family joined by ZWJ
  measured 6 columns where the Rust engines say 2, a skin tone 4, a syllable of jamo 4, CR LF 0,
  a control character inside a text 0 instead of 1, a soft hyphen 1 instead of 0. Now
  `web/src/zymbol/width.js` ports the crate's `width_in_str` state machine over its tables, which
  `web/tools/gen_width.mjs` reads out of the `unicode-width` of `Cargo.lock` (0.2.2, Unicode 17).
  `web/tests/test_width.mjs`, in the gate, holds it to the binary on all 1 112 064 code points and
  4 000 texts. The playground's canvas measures with the same function.
- **`std/text`: `utf8(s)` and `from_utf8(b)`** — a text and the bytes UTF-8 writes it with,
  both ways, in memory (C-2 of `zymbol-design/CHARACTERS.md`). The bytes are a String of
  Chars `0x00`–`0xFF`, as `io::read_bytes` gives them. Bytes that are not UTF-8 are a soft
  `##IO` that counts the ones that were — `not UTF-8 after 2 valid bytes` — as Python's
  `UnicodeDecodeError.start` does (a ZyDDT cell holds the four engines to Python on 14
  invalid sequences); a Char past `0xFF` is a `##Range`. Before, the only way to the bytes
  was a file round trip. The browser validates by hand, since `TextDecoder` does not say
  where the bytes stopped being UTF-8.
- **zyjs: the bare bars after a value inside `(…)` and `[…]`.** `f("ab" |0x41|)` and
  `["x" |0x41|]` were a parse error in both browser engines while both Rust engines ran
  them: D-25's juxtaposition rule reached statements only (found writing C-2's probes).
- **`std/text`: `graphemes(s)`** cuts a text into its extended grapheme clusters (UAX #29)
  and gives an Array of Strings, one each: what a reader takes for one letter, `e` + U+0301,
  a flag, a family joined by U+200D. A Char stays one code point. The browser engines use
  a table generated from Unicode 17, the version of the Rust engines' `unicode-segmentation`,
  which passes that version's `GraphemeBreakTest.txt`; zyjs's `std/term` cuts by it too,
  instead of the browser's `Intl.Segmenter` (D-19; GAP-ZYE-007).
- **`std/text`: `upper`, `lower` and `fold`** — upper case, lower case and case folding, by
  Unicode's rules with no locale. `upper` and `lower` are the full mappings (`ß` → `SS`,
  with the final sigma), take a String or a Char and give a String. `fold` keeps the length,
  one code point for one, so a position found in folded text serves in the original; it
  gives back the type it was given. The browser engines carry a table generated from the
  Unicode version Rust uses (`web/src/zymbol/casemap.js`), because a browser's own
  `toUpperCase` follows the Unicode it shipped with: Node 24 and Rust 1.100 differed on 41
  letters (D-18; GAP-ZYE-010, GAP-TET-005).
- **`<<| k, m` reads the modifiers held with a key** (and `<<|? k, m`): `m` is an Int, Shift
  = 1, Alt = 2, Ctrl = 4, added together, so Shift+→ and Ctrl+→ are no longer both `→`.
  `<<| k` alone is unchanged. Shift is not reported on text, because `'A'` already says it,
  whatever the platform or Caps Lock, and Ctrl+Alt on a printable character is AltGr, with
  `m = 0`. In all four engines, with a new VM instruction `ReadKeyMods` (D-14, D-15;
  DIS-ZYE-002, DIS-ZYE-003).
- **Home, End, Page Up, Page Down, Delete, Shift+Tab and F1–F12 arrive as glyphs** —
  `⇱ ⇲ ⇞ ⇟ ⌦ ⇤`, `①`–`⑫` — the way the arrows do. They all arrived as `'\0'`, the value
  `<<|?` gives when no key was pressed (D-13; DIS-ZYE-001).
- **`>>~ (row, col)` with nothing to print shows the terminal's cursor there**, and
  `>>~ (0, 0)` hides it. `>>|` still begins with it hidden. It stays where it was put while
  the program draws elsewhere and clears the screen: every frame ends with it back there.
  It is the terminal's own cursor, so it blinks, keeps the shape the user chose, and a
  screen reader follows it. A place outside the screen's numbering is a `##Range`, and the
  form is refused outside `>>|`. Under `--keys` a frame with the cursor shown ends with a
  line `[cursor row,col]`. In all four engines, with a new VM instruction `ShowCursor`; the
  playground draws a blinking block over the cell (D-16; DIS-ZYE-004).
- **A change of the window's size wakes `<<|` with `'⤢'`** (U+2922, `m = 0`), and `<<|?`
  returns it too, so a program asks `>>?` again and redraws. It learned nothing until the
  next key, and an editor had to poll. The playground sends it when its panel changes
  size, keeping what was drawn, and `--keys` gains the step `RESIZE rows cols` (D-17;
  GAP-ZYE-012).
- The `--keys` script names those keys (`HOME`, `END`, `PGUP`, `PGDN`, `DEL`, `BACKTAB`,
  `F1`…`F12`) and takes `SHIFT+`, `ALT+` and `CTRL+` in any order before any key:
  `CTRL+ALT+DEL`, `SHIFT+RIGHT`. A key script and a real keyboard go through one rule,
  `zymbol_common::keys`.

### Fixed

- **`io::read` and `io::read_bytes` of a file larger than the program may have are a
  `##Memory` that `!?` catches** (GLB-156). Reading asks for the whole file at once, and a
  request that alone passes the limit could only be refused by ending the process: a file of
  4 GiB under a limit of 1 GiB stopped with status 1 inside `!?`. The size is now asked first,
  as `$*` already did. `read_bytes` sizes its text before building it, and keeps the buffer of
  an ASCII file instead of copying it: ×1.03 of the file where it was ×2.
- **Inside a cgroup, the kernel no longer kills a program before the memory guard does**
  (GLB-157). The program's own wall — a cgroup, `--max-memory`, `ulimit` — had a hard margin of
  0, and the guard reads the system every 16 MiB asked for: between two readings small
  requests reached `memory.max`, and the kernel's SIGKILL ended the program with no message (the desktop said *"an application was forcibly stopped"*). The
  margin is now two readings, 32 MiB.
- **With the swap counted, the RAM alone still raises a `##Memory`** (decided by the author on
  2026-12-18). The swap's free space counted as available, and the kernel writes pages out
  more slowly than a program grows: the RAM fell to 50–150 MiB on GitHub's runners and to
  19–27 MiB on a Raspberry Pi before the swap took any of it. A program is now warned when the
  RAM alone would fall under half the reserve — never stopped for it: the swap still counts.
- **macOS: the system's wall holds** (GLB-160, the author's option C). Its reader took
  `kern.memorystatus_level`, which macOS keeps up by compressing pages and growing a swap with
  no cap: on GitHub's runners a program pushed 21.8 GB into the swap and none of 32 concurrent
  ones was stopped. The swap the system pays is taken out as on Linux, and the kernel's own
  pressure level is read: a warning raises `##Memory`, critical pressure stops the program.
  A third signal came from tracing what was still killed: the memory compressor. Pages that
  compress well — a text of one letter, a buffer of zeros — fill it with the level at 76 % and
  no pressure reported, and the kernel kills the process with the most memory compressed once
  it holds 98 % of the pages it may (44.9 GB on those runners). Its room is now a wall of its
  own, with the system's band: `##Memory` under the reserve, a stop under half of it; and
  `mem::available()` is never more than that room.
- **Inside a cgroup, the guard no longer counts dirty page cache as room** (GLB-159). A
  cgroup's room was `memory.max − (memory.current − inactive_file)`, the kernel reclaiming
  inactive cache before it kills. A file of 256 MiB written and read straight back was still
  dirty: the guard counted it as room, cutting it into lines grew into it, and the kernel,
  unable to reclaim it before the disk had it, killed the program — on GitHub's runners, x86
  and arm, glibc and musl, in every sample. Only clean cache is credited now (`inactive_file`
  less `file_dirty` and `file_writeback`), and never more than `memory.current` holds besides
  the program's own resident memory.
- **One operation that builds millions of values raises the pending `##Memory` as it goes**
  (GLB-158). The engines raised one at a call and at the turn of a loop, and `$/` makes
  neither: 256 MiB of text cut into lines crossed the soft line and went on to the hard one,
  status 1. `$/`, its fused forms in the VM and `io::read_lines` look every 1024 values, give
  up, and drop what they built. Other single-step builders are not audited yet
  (`MEMORY_LIMITS.md` § 4).
- `zymbol fmt` no longer splits a short array one element a line because it holds negative
  numbers (IDEA-TET-008). `-1` is a unary minus over a literal, and the width estimate
  counted it as a 20-character expression: two of them pushed `[0, 0, -1, 0, 1, 0, 0, -1]`
  past the 60-character inline limit, and a table of piece shapes grew from 28 lines to 150.
  A unary now counts its operator, its operand and the parentheses the formatter adds.
- zyjs writes `#^.N|…|` as the Rust engines do (BUG-VMJS-001): an exact tie rounds to even
  and `{:.0e}` has no point — `#^.0|2.5|` is `2e0`, where it was `3.0e0`. It now shares
  `fmtScientific` with zymbol_vm.js instead of keeping its own copy
  (`corpus/casts/sci_ties_round_to_even.zy`).
- zyjs gives the text back from `#|…|` when it spells an integer outside ±(2^53−1)
  (BUG-TET-009), as the Rust engines and its own `<< #|v|` do; it answered
  9007199254740992 for `"9007199254740993"` (`corpus/casts/cast_int_out_of_range_stays_text.zy`).
- The language server ends when it is told to. It waited inside `initialized` for the answer
  to registering a file watcher, which a client that never offered dynamic registration does
  not send, and that held the `exit` queued behind it; and tower-lsp 0.20 only notices `exit`
  on the message after it, so even without that a server whose client kept the pipe open
  stayed alive. The watcher is registered only when the client says it accepts one, and
  `run` ends the process on `exit` — 0 after `shutdown`, 1 without it, as the protocol asks.
  Each `zyq suite` had been leaving two `zymbol-lsp` behind (`lsp/lsp_parity.py` and
  `web/tests/test_lookalike.mjs`); 64 had piled up on one machine. Both harnesses now shut
  the server down and kill it if it is still there.
- A reserve under the level where the kernel stops `MemAvailable` from falling is reached
  (D-35). Under pressure the kernel keeps memory "available" by writing the coldest pages of
  the machine to disk, so it stopped falling between 500 MiB and 1.4 GiB on a 15 GiB
  workstation; with the reserve at 0 a program took 6 GiB of disk swap and was still growing
  when a watchdog killed it, and the same holds for the default reserve on a small machine
  with a swap file. When the swap does not count, the growth of the system's disk swap in
  the current spell is now taken out of what is available (a spell ends after a minute
  without growth) — the system's and not the program's own `VmSwap`, since the pages written
  out are the coldest anywhere, often another program's. Measured on the workstation, with a
  watchdog: every reserve-0 run now ends in a caught `##Memory` or a clean stop, pushing
  0.8–2.2 GiB into the swap instead of all of it. Linux only; the Windows and macOS readers
  do not take it out.
- Releasing a value nested millions of levels deep no longer overflows the stack (GLB-154).
  `a = [a]` ten million times — or a dictionary or tuple built the same way — aborted with
  `stack overflow` and status 134 when the program ended, in the VM at ten million levels and
  in the tree-walker at forty, with no memory pressure at all: the release of a collection
  descended into its elements one stack frame a level. The contents of arrays, tuples,
  dictionaries and captures (`zymbol_common::nest`) now count how deep releases go, and past
  256 levels release from a list. Cost, callgrind on `zyquality/bench/`: 0 to +0.3 %.
- A container's memory limit is the program's own wall, not the host's: inside
  `MemoryMax=256M` the reserve's floor of 256 MiB left a program nothing, and an array was
  stopped at 262 145 elements; it now grows until the next doubling would not fit (D-35). A
  `##Memory` raised because the *next* doubling would not fit says so — `the next step,
  32 MiB more, would leave …` — instead of what is left now, which read as a contradiction
  (`the system has 10 MiB left, under the reserve of 0 B`).
- A program that reaches for a cast to read a text as a number is told the form that does it,
  `#|text|`. `###`, `##.` and `##!` of a String, and `+` between a text and a number, add
  `help: to read a text as a number, write #|text|` in all four engines; between two texts
  `+` keeps only its guidance about juxtaposition. `zymbol check`, and the browser's, refuse a
  cast of an operand known to be a String before it runs, as `##!` of a Char is refused since
  D-25 (D-34; GAP-ZYE-008: ZyEdit summed digits by hand because the error did not say). Held
  by `corpus/errors/runtime/cast_on_text_caught.zy` and `corpus/errors/semantic/cast_on_text.zy`.
  A program that caught `###"hello"` at run time is refused too, as one that caught `##!'a'`
  has been since D-25; four corpus files that did so now hide the operand's type behind a
  function, so they still reach the refusal and catch it.
- A range written where it cannot be gets the same sentence in all four engines, *"ranges can
  only be used in for-each loops"*, with its `= help:`. `>> 1..3` said *"expected expression,
  found '..'"* in the two Rust engines, and `? 1 < 2..3 { … }` said *"expected '{' to start
  block"* in the browser ones. Found while correcting BUG-ZYE-009; held by
  `corpus/errors/parser/range_in_output.zy` and `corpus/errors/semantic/range_compared.zy`.
- `$^+`/`$^-` now order characters — `['b', 'A', 'a']$^+` is `[A, a, b]`; it returned the
  array untouched, and `$^-` reversed it — and refuse elements with no natural order
  between them (arrays, tuples, dictionaries, a mixed `#[…]`) with a `##Type`
  (`$^+ cannot order Array and Array`) instead of returning them untouched. In all four
  engines (D-08; GLB-152).
- Inside `>>|`, the VM writes `¶` as CR LF, as the tree-walker always has. It wrote LF, which
  in raw mode moves down without going back to the first column, so `>> … ¶` came out as a
  staircase in the default engine since v0.0.11 (ZYVM-033).
- In the playground, Tab, Backspace and Ctrl+letter reach `<<|` as they do in a terminal
  (`0d9`, `0d127`, the control character). They arrived as `'\0'`, `'\0'` and the letter:
  the browser never received the v0.0.9 fix (BUG-ZYB-006). A modifier pressed on its own is
  no longer queued as a `'\0'` key ahead of the key it belongs to (ZYJS-074).
- In the playground, `>>|` draws a text by grapheme cluster, in the columns `std/term` gives it.
  It stepped by code point: Chaturanga's Devanagari came out as loose signs and pushed the
  frame's right border off its column. On the light theme, a color a program asks for without a
  background is given enough contrast to be read — Serpiente's white menu was invisible
  (`web/src/playground/canvas-text.js`).
- `zymbol fmt` writes `>>| {` with one space; it wrote two in every program with a TUI block
  (GLB-153).
- In the VM, an output argument that is a script variable some function reaches — by
  calling the lambda kept in it — gets the value written back through `<~`: after
  `swap(f<~)`, a function calling `f` called the lambda from before the call. The write
  reached the variable's register and not the slot the function reads. In both VMs, the
  Rust one and `zymbol_vm.js` (BUG-ZYE-011).
- **Inserting with `$+[i]` and removing a run with `$-[a..b]` / `$-[a:n]` no longer copy the
  array** when the variable is its only owner, in all four engines: the tail moves, as
  `$-[i]` and `[i]$~` already did. Each Enter in a 10 000-line ZyEdit buffer copied the 10 000
  lines (BUG-ZYE-014).
- The VM no longer keeps a collection alive in a temporary after its statement: a literal
  built inside another (`[(big, 1)]`) held the tuple, and the first edit of the array taken
  out of it later copied all of it. A parameter named like a script variable no longer gives
  that variable a second owner, which made every call that lent it through `<~` copy it
  (BUG-ZYE-011).
- `zymbol package` warns about a `zyp.toml` key the manifest does not define (`W012`)
  instead of dropping it in silence. Chaturanga and ZyBank wrote `description`; the key is
  `desc`, and their description never reached `zyp.json` (D-12).
- `verify-deb.sh` runs the tree-walker by name: since v0.0.11 its "tree-walker" run was the
  VM, so the packaged tree-walker was never run. The unit-test job of `gate.yml` takes
  `zyquality`'s branch of the same name, as the gate job does.
- Without the SignPath secrets, the Windows release workflow builds the `.msi`, keeps it as
  an artifact and **skips** its signing job, with the manual steps in the run summary,
  instead of failing (D-11). Nothing unsigned is uploaded, as before.

---

## [0.0.11] — 2026-11-01

An **optimization** release. The register VM is the default engine — in the CLI, and in the
playground through a JavaScript port of it — and what each operation costs was measured — against Python as the reference, and in units a machine does
not change (`--count`, `zyquality/cost/`) — and brought down without changing what a
program means. Late in the branch the safeguards `interpreter/AGENTIC.md` § 12 still held
open were each decided by the author and implemented: an agent's program can now be refused
before it runs, stopped after a time, and given values that never become shell syntax.

Each entry names the finding it comes from, in `ZyDDT/HALLAZGOS/` (`GLB-…` in `GLOBAL.md`,
`ZYTW-…`, `ZYVM-…`, `ZYJS-…` in the engine's file); `G1`…`G8` are the rows of
`AGENTIC.md` § 12; `PERF-…` is `zyquality/bench/big/HALLAZGOS.md`; `D1`…`D8` and the stages
3.1–3.4 are `ROADMAP_V0011_ES.md`. `IMPL_V0011.md` is the account of the release.

### Known issues

What is still open at this tag is listed in one place,
[`ZyDDT/PENDIENTES.md`](https://github.com/zymbol-lang/ZyDDT/blob/v0.0.11/PENDIENTES.md)
(in Spanish), each row pointing at the record it comes from.

### Changed — rules a program can break on

- **`zymbol run` runs the register VM.** `--tw` asks for the tree-walker; `--vm` is still
  accepted and changes nothing (D3). The REPL stays on the tree-walker (D2). Stage 1.
- **A value placed in `<\ … \>` reaches the shell as one quoted word** (G2). What is written
  in the command goes to the shell as it is; every value, side by side or as `{v}`, is one
  word (a collection, one per element). A program that put quotes around a value by hand now
  passes those quotes along: write `<\ "test -f " ruta \>`, not `<\ "test -f '" ruta "'" \>`.
  Through `cmd.exe`, a value holding `"`, `%` or a line break is a soft `##IO`.
- **A unary applies to its operand with its postfix**: `-v[1]` is `-(v[1])`, `!seen$? x` is
  `!(seen$? x)`. The Rust parsers read `(-v)[1]`, negating an array (GLB-145). `>> +a` is
  accepted at the start of an output item, as `zyjs` already did (GLB-127).
- **A dictionary literal that writes a key twice is refused** before the program runs —
  `key 'a' appears twice in the dictionary` (GLB-131; `zymbol-design/COLLECTIONS.md` § 5).
- **More than 10 000 active calls is a `##Depth` error** that `!?` catches, the same number
  in every engine; a tail call does not count (D7, GLB-133, ZYTW-017). Until now a deep
  recursion aborted the process with `stack overflow` and no Zymbol error.
- **A negative integer written in a base carries its sign in front**: `0x|(0 - 255)|` is
  `-0x00FF`, as Python's `hex(-255)`. The Rust engines printed an `i64`'s two's complement
  (GLB-136).
- **`>>` takes an interpolated string as a string literal**, so operators and postfixes apply
  to it: `"a{x}"$#` parses (GLB-144).
- **The count of `#?` on a number is the length of its display**, sign and point included:
  `-2.5` is 4. `zyjs` changes; the Rust engines already counted so (GLB-146).
- **Reassigning a name `\` destroyed gives it back where `\` took it from**, from any block
  of its strong environment — a `?`, a loop's body or variable, a destructuring (GLB-147).
- **A range or a comparison inside a list pattern means what it means in an arm**:
  `[1..5] =>` against `[3]` matches. The three engines gave three answers (GLB-148).
- **A comparison pattern accepts a Number scrutinee** in `check` (GLB-149).

### Added

- **The playground runs the register VM** (`zymbol_vm.js`, decided by the author on
  2026-10-30). The program is checked as before, then compiled by a JavaScript port of
  `zymbol-compiler` to the VM's bytecode — the bytecode the Rust compiler builds, compared
  instruction for instruction over the corpus, the example pool and the applications — and
  run by a JavaScript port of `zymbol-vm`. The tree-walker, `zymbol.js`, stays one click
  away: a `VM · TW` picker beside ▶ Run, remembered per browser, `?engine=vm|tw` in the
  address. While a program runs, ▶ Run is ■ Stop: the VM has no step ceiling, and hands the
  page back between slices of work. The gate grades it as a fourth engine, `zyjsvm`, with
  the browser's exclusions. The evidence and the tools are in `web/zymbol_vm/`.
- **`zymbol run --deny <effects>`** refuses a program, before any of it runs, if anything it
  can reach — every module it imports and every file it runs — uses a denied effect: `io`,
  `net`, `db`, `time`, `random`, `shell`, `sub`, `stdin`, `argv`. **`zymbol check --effects`**
  lists that surface with file and line (G1).
- **`zymbol run --timeout <s>`** stops a program after so many seconds of wall clock, with
  exit status 124, and ends the commands `<\ \>` started (G3).
- **`random::semilla(n)`** fixes `std/random`'s generator from that point: the same seed
  gives the same sequence in all three engines (G8).
- **A time limit for `std/net`**: per request (`net::get(url, [], 5)`, `net::head(url, 5)`)
  and for the process (`net::timeout(s)`, which returns the previous limit; `0` is none).
  ZethyCLI G1.
- **Two warnings of `zymbol check`** (and of `run`, before running, and the editor): a read
  that `\ x` has certainly destroyed (G4), and a `??` with no `_` arm that is not provably
  complete (G5). The run-time errors stay; `!?` still catches them.
- A warning where an edit starts a line inside a `>>`, which makes it an output item
  (GLB-137).
- **The compact build** — `cargo build --release -p zymbol-cli --no-default-features` leaves
  out `zymbol lsp`, `zymbol repl` and `std/net`: 100 crates instead of 210, 6.6 MB instead of
  12.3 (measured 2026-10-20). `lsp`, `repl` and `http` are features, on by default (3.2).

### Changed — building

- **`std/db` is no longer a default feature**: `cargo build --release --features db` turns it
  on. Every Linux and macOS release was already built without it; the Windows release keeps
  it (D4). A binary without it answers `module not found: std/db`.
- **The VM's terminal and host are traits** (`zymbol_vm::host`); `zymbol-host` is the native
  one, and `zymbol-vm` depends on no system library (3.1). The compiler and the VM build for
  `wasm32`, and the gate checks that they do (3.4).
- The static Linux binary (musl) allocates with mimalloc, tuned not to hoard: musl's own
  malloc made it 17× slower than the `.deb` at building a text in v0.0.10 (PERF-08, GLB-134).
- **The release has 16 files, not 17**: `SHA256_aarch64_linux.txt` is gone. A second
  workflow built the aarch64 static binary again and published a checksum the binary left
  on the release did not match; its checksum is the one in `SHA256SUMS_aarch64_linux.txt`,
  as the other Linux files' are (GLB-151).

### Performance

What grew with the size of the input and should not have, each held now by a ratio in
`zyquality/cost/`:

- Building a text with `s = s x y` appends in place in the VM (PERF-06, ZYVM-023).
- `@ ch:texto` walks a text with a byte cursor (PERF-04, ZYVM-024, ZYVM-025).
- A slice of a text copies the piece, not the text, through either instruction that slices it
  (PERF-05 a, GLB-130, ZYVM-026); a text keeps its
  character count, so `s$#`, `s[i]` and a slice stop walking it (PERF-05 b, D8, ZYVM-028); a
  text that is not ASCII finds a position from a crumb every 64 characters in the VM and the
  tree-walker, and from its characters in `zyjs` (GLB-139, ZYTW-016).
- The dictionary is an `IndexMap` and finds a key by hash (PERF-03, GLB-132), hashed with
  foldhash, seeded at random per process; it keeps insertion order, so no output depends on
  the seed.
- `m[i>j]$~ v` writes the path where it is, not into a copy of the receiver, in the
  tree-walker and `zyjs` (GLB-140); `m$+ [literal]` no longer copies its receiver in `zyjs`
  (ZYJS-068).
- The tree-walker's `Value` is 24 bytes instead of 120 (ZYTW-019).
- The VM lets go of a call's result when its statement ends: two such calls in a row no
  longer cost twice the memory (ZYVM-022).
- The VM's dispatch: a counted loop and a for-each end each pass in one instruction
  (`RangeStep`, ZYVM-029; `IterStep`); calls push their frame inline, a direct call needs no
  stack check, a tail call inside a module is one (ZYVM-027), `$>`, `$|` and `$<` call their
  lambda on the VM's frames, and `$^` evaluates a comparator that only compares its
  parameters without a call.
- `zymbol check` parses a module once, not once per importer (GLB-143), and a re-export
  layer parses its source once, not once per name (GLB-142).
- A `>>~` reaches the terminal in one write, in both engines: the move, the style, the text
  and the reset used to be an `execute!` each, and each one flushed, so a colored `>>~` was
  four writes and the terminal showed the states in between. The bytes are the same; a clear
  and 23 rows go from 93 writes to 24 (GAP-ZYE-015, `ZyEdit/HALLAZGOS.md`; a screen still
  cannot be shown at once, which is v0.0.12's). The tree-walker now evaluates a `>>~`'s items
  before it writes anything, as the VM always did.

### Fixed

- The VM compiles a Char range as a `??` pattern (ZYVM-032); every element of a list pattern
  is tested as in an arm (GLB-148).
- `@ <expr>` reads its specifier once: a call in the condition ran one extra time in both
  Rust engines (GLB-135).
- A path that goes on past an absent key is `##Key` in the VM, as reading it is (GLB-141);
  the last step of a path into a dictionary adds its key in the tree-walker (ZYTW-018).
- `$[i:n]` refuses in the count's words in the tree-walker (GLB-129).
- `zymbol fmt` is idempotent again on a `??` inside an expression (GLB-138).
- `zymbol build`'s executable gets the compiler's `std/net` and `std/db` (ZYVM-031).
- `zymbol run --timeout` ends the commands it stops with `kill(2)` on their own process group.
  It called `/usr/bin/kill`, which procps-ng 3.3 (Ubuntu 22.04, Debian 11 and 12) reads as
  `kill(-1)`: every process of the user died with the program (GLB-150).
- `zyjs` reads a `??` pattern as a pattern, not an expression, and checks its type against
  the subject's (ZYJS-070, ZYJS-071).
- `zyjs` accepts a lone `\\` as a statement, as both Rust engines do (BUG-VMJS-003); reads
  `"\r"` in a text as a carriage return, not the letter `r` (BUG-ZYE-013); and runs a module
  whose function uses an import alias's name as a local — GoL did not start in the browser
  (BUG-VMJS-006). The three are in `web/zymbol_vm/HALLAZGOS.md` and ZyEdit's.
- Three defects of the Rust engines that the JavaScript port of the compiler found, now
  corrected the way `zymbol_vm.js` corrects them, so both compilers build the same bytecode
  (`web/zymbol_vm/HALLAZGOS.md`):
  - `s$- "abc"` on a text shorter than the pattern panicked both Rust engines with exit
    code 101, which `!?` cannot catch; the text now comes back as it was (BUG-VMJS-002).
  - After a block that creates variables, a runtime error in the VM could cite the line
    after its own: clearing the block's variables skipped the bytecode's source table,
    which lost an entry per variable (BUG-VMJS-004).
  - `(f() + 0.5) + 1` called `f` twice in the VM: a left operand typed Float or String was
    compiled again when the immediate form did not apply (BUG-VMJS-005).

### Removed

- `interpreter/MANUAL.md`, a v0.0.4 snapshot frozen since v0.0.5 (2026-10-21). The history
  of the language is this file and git.

### Documentation

- GUIDE, REFERENCE and IMPLEMENTATION at v0.0.11; GUIDE § 1 describes `--deny`,
  `check --effects` and `--timeout`. The canonical `zymbol-lang.ebnf` carries GLB-145's
  grammar, which on 2026-10-21 reached only its copy in IMPLEMENTATION.md.
- `AGENTIC.md` § 12: no gap open.

---

## [0.0.10] — 2026-10-12

A **measurement** release. On 2026-09-12 the documents that say what the language
*must* do moved to a repository of their own, `zymbol-design/`, under one new file:
`PREMISES.md`, twenty-nine premises with an id each, whose rank is **source**. ZyDDT
then asked every engine the same question some 1 700 times and reported who disagreed:
**200 findings** since the v0.0.9 tag (`GLB-008…125`, `ZYTW-002…015`, `ZYVM-003…021`,
`ZYJS-014…062`), none of them open. Almost nothing below was planned as a feature.

Each entry names the finding it comes from. The finding — in `ZyDDT/HALLAZGOS/` — is
where the measurement, the alternatives and the author's decision are written; this
file says what changed. [IMPL_V0010.md](IMPL_V0010.md) is the account of the release.

The findings are written in **Spanish**, in [ZyDDT](https://github.com/zymbol-lang/ZyDDT/tree/v0.0.10/HALLAZGOS),
one file per engine and each one a `## <id> — …` heading: `GLB-…` is in
[`GLOBAL.md`](https://github.com/zymbol-lang/ZyDDT/blob/v0.0.10/HALLAZGOS/GLOBAL.md),
`ZYTW-…` in [`zytw.md`](https://github.com/zymbol-lang/ZyDDT/blob/v0.0.10/HALLAZGOS/zytw.md),
`ZYVM-…` in [`zyvm.md`](https://github.com/zymbol-lang/ZyDDT/blob/v0.0.10/HALLAZGOS/zyvm.md) and
`ZYJS-…` in [`zyjs.md`](https://github.com/zymbol-lang/ZyDDT/blob/v0.0.10/HALLAZGOS/zyjs.md).
`MEM-…` and `AGT-…` are premises (`zymbol-design/PREMISES.md`); `D1`…`D5` are the
decisions of 2026-09-15, described in [IMPL_V0010.md § 4](IMPL_V0010.md); `GAP-GOL-…`,
`ERROR-ZYB-…` and `HLZ-…` are in the findings logs of the applications they came from.

### Known issues

- **`>> +a ¶`** — a unary plus at the start of an output item — is refused by `zytw` and
  `zyvm` (`expected expression, found '+'`) and accepted by `zyjs`. `b = +a` and `(+a)` work
  in all three. GLB-127; the fix is one token in the parser.
- **A value a call returns and the caller uses once stays in its register** until something
  reuses it, so two such calls in a row cost twice the memory in the VM (1.8×; the tree-walker
  1.0×). The VM still uses about six times less memory per array. ZYVM-022, held by a cost case.
- **The GitHub Gate shows two "no verdict"** that belong to its environment, not to the
  language: a private repository it cannot clone, and a runner faster than the machine its
  timed cost cases were calibrated on. GLB-128. The local gate and a fresh clone are green.

### Changed — rules a program can break on

**A named function sees only its parameters (MEM-2)**

```zymbol
x = 1
f() { <~ x }        // error: 'x' is read from outside this function
```

v0.0.9 shipped the opposite — *a named function captures the file's variables* — and
this takes it back. The isolation had been retired on 2026-08-24 to resolve
ERROR-ZYB-002; MEM-2 restores it, so a body behaves the same whether it is called or
taken as a value. Measured first: across 1 251 files, four sites read a file variable
from a named function, all four in corpus files testing that rule and none in the
nine applications. Constants (`:=`) are global by definition and still cross.

A **lambda** inherits rather than being excepted (MEM-6): it opens no boundary of its
own and reads what its enclosing scope holds — the file at file level, the function's
parameters and locals inside a function.

**A condition is a Bool and nothing else (GLB-121)**

```zymbol
xs = [1, 2]
? xs { … }          // error: a condition must be a Bool, got [Int]
? xs$# > 0 { … }    // ask what is meant
```

It was a warning, and under that one warning each engine took a branch by rules of
its own: nine of thirteen kinds of value diverged, all three exiting 0. Refused before
running where the type is known; a `##Type` at run time where it arrives through a
parameter, before either block runs. The same for `_?`. There is no truthiness
anywhere now — this was the last surface.

**Collections are strict (D2, revoked and reversed)**

The VM accepted 13 of the 40 malformed `$` forms the tree-walker refuses; it accepts 2
now, and zyjs was made strict in the same step. What the VM had been doing: `"ab"$+ 5` answered `ab5`;
`[1,2]$[1..9]` clamped to `[1, 2]`; `$-[0..2]` emptied the array; and a replacement
count of −1 was clamped to 0, which means *all*, so `"aa"$~~["a":"b":-1]` replaced
the whole string.

**The error family says what is wrong (D1)** — a wrong *type* is `##Type`, a wrong
*value* of the right type (0, negative, out of bounds) is `##Index`, in all three
engines and declared where the error is raised (GLB-088, GLB-091, GLB-094, GLB-097,
GLB-099).

**A constant twice, a loose range, a read into a constant: static errors (D4, D5)** —
`K := 1  K := 2`, a bare `v..3`, `@ (a,b):1..3`, `<< K` and `@ K:xs` are refused by the
shared analyser, same text in every engine.

**The dictionary pattern is written `#(…)` (GLB-122)** — the bare
`(name: n, age: y) = person` kept running a release after the bare literal was
refused. It is refused too, and `@ #(k: a, v: b):rows` is accepted in a loop head,
where the Rust parser had taken only the bare form and zyjs neither. The mark needs its
pairs as well: `#(a, b) = t`, a positional pattern under it, ran in the two Rust engines
and is refused (GLB-123).

**`\ name` is refused on what is not alive (GLB-055)** — on a name that is not
visible, on a constant, a function or a module alias, statically; from a function on
an outer name, `'x' is destroyed from outside this function`. On a module's variable
it ends it **for the module** (GLB-120, REFERENCE L50).

**`_` means private, not reserved** — outside its block a read is undefined and an
assignment declares a new one. `_k°` is a private accumulator; only the prefix `°_k`
is refused.

**A module alias is not a value (GLB-125)** — `x = M`, `M == M`, `f(M)` and a `??`
pattern `M =>` passed `check`, and then the tree-walker failed at run time, the VM
refused to compile and zyjs ran them. A bare alias is refused before running: `'M' is a
module, not a value`. `M::name(…)` and `M.NAME` are untouched.

**One name, one thing (MEM-7)** — a file variable may not take the name of an import
alias (GLB-070); `x.f(…)` is a module call only when `x` is a module (GLB-066); a
dictionary is never addressed by position, nested or not (GLB-065); a variable cannot
be exported (GLB-069); a module member that is not exported is refused before running
(ZYVM-008).

**An unmatched `??` aborts** in the VM as in the tree-walker, instead of yielding `##_`
(GLB-016); a range loop refuses a step that is not positive and bounds that are not
Int (GLB-014); `@! name` and `@> name` are refused — the label goes inside, `@:name!`.

### Added

**`##Kind("message")` builds an error, and `##Kind(m) =>` reads it back** (GoL,
GAP-GOL-003/016) — a soft error *value*: the spelling an error prints as and the kind
a `:!` matches, in any script. The pattern is the first that creates a name; the
binding is a birth like `m = …`, never a shadow.

**A command's exit status is a soft `##IO` that carries it** (GAP-GOL-011) — `exit N`,
then what the command said.

**A subscript takes its own arguments** — `</ app.zy -L es --list />`. The words are
literal, like the path, so the reachable program is still knowable without running it
(AGT-3). And a subscript now runs **in this process**, in the caller's engine: the VM
had shelled out to the first `zymbol` on the `PATH`, always the tree-walker
(GLB-017).

**`zymbol run app.zy --keys app.keys`** — a full-screen program tested without a
terminal: `>>|` draws on a virtual 24×80 screen, `<<|` reads a key script, each block's
last frame goes to the output as text (GAP-GOL-009).

**`zymbol run --count`** — what a program cost, in units that do not depend on the
machine: `count  steps=…  calls=…  allocs=…  bytes=…  copied=…` on stderr. Exact — the
same program gives the same numbers on every run — where the clock moves by tens of
percent on a 20 ms program. `copied` is the elements duplicated because a collection being
written had another owner, the shape behind every quadratic cost this release fixed;
`zyquality/cost/` now asserts 60 counted ratios beside its timed ones.

**A named function as a `??` pattern (GLB-125)** — `?? h { f => … }` asks whether `h` is
the function `f`, by identity, as `==` does. It already worked through a variable; the
declared name failed in the two Rust engines.

**`##'expr`** — an Int code point to its Char, a sibling of `###` and `##.` (ZyBF,
GLB-109). A base-prefixed literal is a Char in any range (GLB-110).

**A slice written high-to-low builds backwards (D3)** — `a$[3..1]` → `[30, 20, 10]`,
and in navigation. The only reversal the language has; `$^-` sorts.

**Four warnings**: an import nobody uses (HLZ-015); code that cannot run (HLZ-016); a
bare expression statement that does nothing (ZYJS-035); an unused constant, called a
constant (GLB-061). `zymbol run` keeps the type phase's warnings when it refuses.

**Arithmetic in the bounds of `$-[…]` and `$[…]`** (GLB-116); **`-1 =>` as a pattern**
(GLB-062); **a string is an array of characters**, so `$~` writes into one; `$>` `$|`
`$<` walk whatever `@` walks.

### Fixed — the register VM

**One dispatch loop, a handler stack, and errors that stay pending (GLB-010)** — a
`!?` could not nest; a `:!` filter that did not match swallowed the error; a `:>`
without a catch had nothing to rethrow; `@!`, `@>` and `<~` crossed a `!?` without
disarming it or running its `:>`.

**A callback of `$>` `$|` `$<` `$^` ran on a second loop that knew 96 instructions
and skipped 49 in silence (ZYVM-004)** — `["a,b"]$> (s -> s$/ ',')` answered `[()]`.
The loop is deleted; the one that remains is reentrant.

Also: `\` did nothing at all for a file variable (GLB-008); a module's state left
through the VM (GLB-009); a function never reaches the shell (GLB-017); float and
big-integer literal patterns (ZYVM-007); an arm with a value and a block runs the
block (ZYVM-009); `d$- v` removes by value from a dictionary (ZYVM-017); juxtaposition
with an Int literal no longer panics (GLB-085); non-ASCII character positions in
`$??` (GLB-083).

### Fixed — the tree-walker

**A block lambda that ends without `<~` gives `##_` (ZYTW-015)** — it aborted with
`block lambda must use <~ to return value` where the VM and zyjs went on, on the
natural shape of a callback.

Also: the analyser did not enter a lambda's block body at all (ZYTW-001); a failing
`:!` skipped `:>` (ZYTW-002); a lambda captures a name it reads only inside a string
(ZYTW-005); a panic on a long `$??` pattern (GLB-082) and a first-N replace that
rescanned its own output (GLB-084); a `<~` in a `??` used as a value leaves the
expression (GLB-107).

### Fixed — the `$` family

**`$^` is stable, and with a comparator it is a merge sort (GLB-073, GLB-108)** — it
was quadratic in all three engines: at n = 4 000 the VM went from 1 102 ms to 21 ms.
**`$??` overlaps**, and an **empty pattern is `##Index`** for `$??`, `$/` and `$~~`
(GLB-078, GLB-079, GLB-081). A `$|` predicate and a `$^` comparator must answer a Bool
(GLB-080, GLB-024).

### Fixed — the analyser

The type checker enters four places it never entered — a lambda's block body, the
arguments of `<\ … \>`, the operand of a cast, and **an identifier used as a `??`
pattern** (ZYTW-001, GLB-075, GLB-112, GLB-124). The last one passed `zymbol check` and then met
three answers: the tree-walker failed half way through the output, the VM refused to
compile, and zyjs read a variable MEM-2 says it cannot see.

Inference, twelve corrections (GLB-092…105): an assignment gives its type to the name
where it was born; an empty array reassigned with elements is not a type change;
`##_` never changes a variable's type (GLB-043); a constraint reaches a parameter only
when every path requires it; the right side of `&&` and `||` does not bind one; one
name in two scopes is two variables.

### Changed — diagnostics

A message names the type, not the value's `Debug`, and never with a symbol; a
dictionary is written `#(k: Int)`. A refusal quotes the token as written (`found '='`,
`'<'` not `'Lt'`). One refusal, one message: the parser's cascade is cut. An
unterminated string says so and stops blaming a brace. An error after a nested block,
in an expression lambda, or from a `??` no arm matches is at its statement's line
(GLB-106, ZYVM-011, ZYVM-012). The arity help shows the signature as the caller
writes it: `expected signature: g(a, b<~)`.

### Performance — an edit happens in place

One shape, found four times: **a collection with two owners is copied by its first
edit.**

- **An output parameter is the caller's variable, lent** (GLB-117, REFERENCE L49).
  2 000 calls of `put(t<~, i, v) { t[i]$~ v }` over 16 000 elements: 2 808 M
  instructions → 55 M in the tree-walker, 1 204 M → 19 M in the VM. What the function
  wrote before failing stays written; one variable cannot be two output arguments of
  one call.
- **Module state in the VM is edited where it lives** (ZYVM-003, ZYVM-013).
- **A module's state lives in one place in the tree-walker** (ZYTW-010): 12 000 calls
  writing one cell of a 12 000-cell table, 1 930 ms → 27 ms. A frame that failed also
  stops losing what it had written.
- **A file variable is mirrored only where a function can reach it.**
- **A call frame holds what the function needs at once** (ZYVM-010) — `drop_glue` was
  10–20 % of the VM's time.
- **`name = name <op> …` is one evaluation, left to right, in place** (GLB-115).

### Tooling

- `zyquality/cost/` — a gate on *ratios*: growth when the input quadruples, a call
  against the same code inline.
- `zyquality/docs/llm_verify.py` — `LLM.md` behind probes that run in all three
  engines. Its first run found one false claim in the document and two divergences
  (ZYJS-061, GLB-124). In zyjs, `nums$> (double)` ran where the Rust parser refuses it,
  and a hot name was accepted as a `??` pattern (ZYJS-062).
- `axes/condition.toml` — 13 kinds of value × 5 places a condition is written.
- The suites of `web/` that need only `node` run inside `zyq suite`.
- `zyddt findings` computes what is open from each finding's own state line; a header
  that contradicts its finding is red.

### Documentation

`PREMISES.md`, `COLLECTIONS.md`, `SYMBOLS.md`, `MEMORY_MODEL.md`, `FORMATTER_RULES.md`,
`I18N.md`, `USERAPPI18N.md`, `LDV.md` and `DESIGN_STD_DB.md` live in `zymbol-design/`.
`AGENTIC.md` is new and derived: it measures the premises and names their ids.
`zymbol-lang.ebnf` is at 3.4.0 with the forms this release added, each probed in all
three engines. GoL (the ninth LDV application, the first escalated to one) and ZyBF
(the first mini LDV) are in the README.

---

## [0.0.9] — 2026-09-09

The Windows work that began as `v0.0.8_HotFix01` belongs here. Eleven findings is not
a patch on top of a release, so there is **no 0.0.8.1**: the branch became `v0.0.9` and
those corrections ship inside it. See [WINDOWS_V009.md](WINDOWS_V009.md).

This is also the first release with a gate that runs somewhere other than the author's
machine. `.github/workflows/gate.yml` assembles the twelve checkouts ZyQuality, ZyDDT
and ZyFmtCheck resolve against and runs them on every push, and `verify-linux-packages.yml`
can reach the corpus again — it could not, once the corpus moved out of this repository,
which would have published this release with no Linux package at all.

### Added

**Decision 19 enforced: discarding a consulting `$` is dead code, and says so**

```text
s$~~["a":"X"]
warning: this statement does nothing: `$~~` builds a value and it is discarded
```

COLLECTIONS.md § 1 splits the `$` family in two: the editing half modifies when
its result is discarded (decision 12), and the consulting half always builds, so
discarding one is dead code. The second half was documented and enforced
nowhere — that line ran, changed nothing, and none of the three engines said a
word. The same shape that made BUG-ZYB-002 silent, and the one already closed
for a bare identifier (ERROR-ZYB-001).

Ten operators — `$#` `$?` `$??` `$[..]` `$>` `$|` `$<` `$/` `$*` `$~~` — one
warning each, identical wording in all three engines. A list rather than "not an
edit", so a new operator has to be classified deliberately instead of falling
into a default. `$!`/`$!!` are not in it: propagating an error is an effect.

Found by walking the whole edit model operator by operator, which is also what
turned up the rest of this entry.

**Two false type warnings, on the documented way to sort and to concat-build**

```zymbol
arr = [3, 1, 2]
arr$^+          // warning: 'arr' was [Int] but assigned [?]
b = [1, 2]
b$++ 7 8        // warning: 'b' was [Int] but assigned [Any]
```

Sorting reorders; it does not retype — the inference answered
`Array(Unknown)`. And `$++` answered `Array(Any)` one line after checking that
every item fits the base, contradicting its own check. Both fired on the
documented in-place form, in the two Rust engines only, so they were live
divergences as well as false.

**The browser engine could not parse a deep path at statement position, except
after `$~`**

`d["n">"l"]$+ 9` raised "a navigation step is a position or a key, got bool"
while both Rust engines navigated two levels: at statement position the bracket
is consumed before the nav parser sees it, so `i>j` arrives as a comparison.
The `$~` branch already rebuilt the path from it; every other edit fell through
with a boolean for an index. Same rebuild, one branch earlier, and the two
copies of the flattening are now one named helper.

**The whole model, measured**: every editing operator against every receiver
shape — bare name, dot, bracket, navigator, and mixed — is
`corpus/collections/edicion_modelo_completo.zy`, and all three engines agree on
every line.


**The dot writes what the dot reads — and a deep write has one form**

```zymbol
d = #(a: 1, x: #(y: 2))
d.a$~ 9              // ✓ new: exactly `d["a"]$~ 9`
d["x">"y"]$~ 5       // ✓ the deep write
d["x"]["y"]$~ 5      // ✗ error: this edit has nothing to write into
d.x["y"]$~ 5         // ✗ the same error
```

COLLECTIONS.md documents two ways to reach a key — `u.nombre` for keys that are
identifiers, `u["nombre"]` for any key. Both read; only one wrote, and nothing
anywhere said why. The asymmetry was inherited, not decided. `d.k$~ v` is now
exactly `d["k"]$~ v`: same place, same rule of the result, same key added when it
was not there. `::` stays out — it addresses a module's namespace, which is not
a place to write.

A path may mix the two spellings in any order — `d.x["y"]`, `d["x"].y`,
`d.x.y` — because the dot is a *different syntax*, not a second spelling of the
same one. Only a bracket directly after a bracket is refused: `d["x"]["y"]` is
the navigator written twice, and `d["x">"y"]` is the form.

**Found while closing that: a silent data-destruction bug across the whole
editing family, which the gate could not see.** A statement-level edit desugars
to `name = <the same expression>`, and the expression returns the *receiver* it
edited — which is exact only when the receiver IS the name. It was not checked,
so:

```zymbol
d = #(a: 1, x: #(y: 2), lista: [1, 2])
d["x"]["y"]$~ 9      // d became (y: 9) — every other key gone
d["lista"]$+ 3       // d became [1, 2, 3]
```

Exit 0, no diagnostic, and all three engines agreed, so no consensus run could
see it. `$~` was the visible corner; `$+`, `$++`, `$-`, `$^` and the rest had it
too, with any indexed receiver.

A receiver that lives inside the name is now rewritten into a **deep write at
its path**, which is machinery all three engines already had. So
`d.lista$+ 3` appends to the list and leaves the other keys alone, and
`d.x["y"]$~ 5` writes three levels down. The functional form is untouched,
because nothing is written back:
`a2 = a["meta"]$~ (a.meta["code"]$~ 200)` composes as it always did.

**The rewrite made the formatter refuse two files**, which is FORMATTER_RULES
§12 doing its job: the parser produced a shape the author had not written, and
the token gate saw it. `Assignment` now carries `written` — the edit as it was
spelled — and the formatter reprints that. Same remedy as the literal fix above,
and the same rule: record the surface form the AST would otherwise lose.

**And decision 20, promised in a comment and never implemented.** `f()[1]$~ 5`
and `d.x["y"]$~ 9` edit something nobody holds. The comment on
`in_place_edit_target` had said they are "refused rather than silently doing
nothing" since it was written; nothing refused them — the statement fell through
to `Statement::Expr`, ran, and threw the result away. The browser engine *did*
refuse them, so this was a live three-engine divergence as well. Now refused
everywhere, with two different helps: a chain from a name wanted the navigator,
anything else wanted a variable.

**What it cost, measured before deciding**: across the corpus, the applications
and the playground examples there are 170 one-level writes and 14 deep `[i>j]`
ones — and **zero** chained `[a][b]` writes and **zero** dot writes. Both halves
of this change cost nothing to migrate. The one mixed-form occurrence,
`a.meta["code"]$~ 200` in `corpus/collections/named_tuple_update.zy`, is the
functional form and still parses.

Pinned in `corpus/collections/escritura_por_punto.zy` (every spelling, and the
whole editing family), `corpus/modules_scope/escritura_profunda.zy` (deep writes
into module state, direct and through a re-export layer), `reject/collections/11`
(chained brackets) and `reject/collections/12` (an edit with no name at all).
Reported from zyCoin.


**`#,` and `#^` write their digits in the active numeral script**

```zymbol
#०९#
>> f ¶            // १२३४५६७.८९   followed the mode
>> #.2|f| ¶       // १२३४५६७.८९   followed it
>> #,|n| ¶        // 1,234,567    did NOT
```

The two format operators built their text with the host's formatter, which
writes ASCII, so a program printed the digits one way with `>>` and another way
one line later — **two spellings inside the same output**. The precision
operators had always followed the mode; these two never did.

The same in all three engines, so `zyq consensus` could not see it, and no
corpus file printed `#,` under an active mode. It surfaced from ZyBank, whose
money formatter reimplemented thousands-grouping by hand — sixteen lines
rewriting an operator the language already had — precisely because the one that
existed could not be used under a locale.

Pinned in `corpus/i18n/formato_sigue_al_modo.zy`. The separators followed in a
second pass — the entry below.

**The separators follow the script too, and the pair never inverts**

```zymbol
#٠٩#
>> 1234567.89 ¶        // ١٢٣٤٥٦٧٫٨٩   was ١٢٣٤٥٦٧.٨٩
>> #,.2|f| ¶           // ١٬٢٣٤٬٥٦٧٫٨٩  was ١٬٢٣٤٬٥٦٧.٨٩
```

Rendering the digits in a script and then punctuating them with ASCII was half a
translation. A numeral script now selects the separators as well, **where it has
separators of its own** — and the bar for that is objective: Unicode must name
the character a numeric separator *for that script*. Exactly one script clears
it, Arabic, through U+066B ARABIC DECIMAL SEPARATOR and U+066C ARABIC THOUSANDS
SEPARATOR, for both of its digit blocks. The other 67 write ASCII `.` and `,`,
which is what they do in practice; a Devanagari-specific decimal point would be
an invention, and a script whose separator is settled by locale preference
belongs to a locale table this language does not carry.

**What did not change is the pair.** `,` groups and `.` divides, in every
script. There is no mode and no argument that inverts them, and a program that
wants `100.000,00` builds it. A settable pair would make every number ambiguous
until you knew the setting it was written under — a cost paid by every reader to
spare one writer. This closes IDEA-ZYB-001 as a decision, not as an
implementation.

Reading stayed script-blind while writing stopped being so, which is what keeps
`corpus/i18n/numeral_mode_round_trip.zy` true: `٤٫٧٥` and `٤.٧٥` are one number,
as a literal and through `#|…|`. The thousands separator is refused on input in
every script, exactly as `#|"1,234"|` already refused it — `#,` is the one
operator whose result is text, and text is not read back.

Two goldens moved, both floats under an active Arabic mode. Pinned in
`corpus/i18n/separadores_de_la_escritura.zy`.

While measuring this, `zymbol fmt` turned out to rewrite `४२` to `42`. It
predates the separators; it is fixed in the entry below, and it was far bigger
than that one line said.

**`zymbol fmt` prints a literal as it was WRITTEN, not as its value renders**

```zymbol
a = ४२          // → 42
b = ٣٫٥         // → 3.5
d = 0xFF        // → 'ÿ'
f = 0o17        // → '' — a raw U+000F, written into the source file
g = 1e10        // → 10000000000.0
i = 007         // → 7
```

**Eleven of sixteen literal forms did not survive a format.** A literal reaches
the AST as a *value*, and many source forms share one value — `४२`, `0x2A`,
`0b101010` and `42` are all `Int(42)` — so printing the value picked one
spelling and threw the author's away. A program written entirely in Devanagari,
which GUIDE.md calls a first-class Zymbol program, stopped being one the moment
it was formatted. `0o17` was the sharp end: its value is a `Char`, so the
formatter wrote a quoted raw U+000F into the file.

FORMATTER_RULES.md already settled whether this is a defect. §1 says the
formatter is a whitespace normalizer and is NOT an expression transformer, and
§10 lists the *only* intentional differences between input and output — the
spelling of a literal is not among them. §12 names the remedy too: make the
surface form the AST would lose recoverable.

It was recoverable already. The span was on the node and nothing read it, so
the fix is to print the literal's own source text, accepted only when re-lexing
the slice yields exactly that literal and nothing else — a wrong span falls back
to the old behaviour instead of emitting something new. No AST or parser change.

**A real byte offset had to come first.** `Position::byte_offset` is documented
as "byte offset from start of file" and was being handed the lexer's *char*
index — the same number only while the source is ASCII, which is the one thing a
Zymbol source is not obliged to be. Nothing read the field, so nothing had
noticed; slicing with it returned garbage the moment a multi-byte character
appeared earlier in the file. It is now a byte offset, from a prefix table built
once per lex.

**Why four properties and a safety gate all missed it.** The gate compares
*tokens*, and `Integer(42)` is `Integer(42)` whichever script spelled it, so G1
passed legitimately. P1–P4 check reparse, idempotence, runtime output and
comment count; a surface rewrite breaks none of the four. The same blind spot
that hid the `x ->  {` double space (FORMATTER_RULES §4.7). Held now by seven
unit tests in `zymbol-formatter`, which is where a surface property has to be
checked — the corpus structurally cannot see it. REFERENCE L47.

**A named function captures the file's variables, like a lambda**

```zymbol
base = 10
adder(n) { <~ n + base }
>> adder(5) ¶        // 15 — was: undefined variable 'base'
```

One body meant TWO things until now, depending on how it was reached: a direct
call ran in an isolated scope and the same function taken as a value captured.
`adder(5)` failed and `f = adder` then `f(5)` answered 15, with nothing in the
source to say which one you were looking at. GUIDE.md § 10b documented the
isolation as deliberate; it is retired with it (ERROR-ZYB-002).

The rule is the lambda's, and there is only one: **by value, with the write
isolated.** A function reads the file's variables when it is CALLED; assigning
to one of those names inside the body writes a local copy that dies with the
call. It is capture and not sharing, and module state stays the other thing —
a module's functions share its variables and their writes persist, which is what
module state is for and the only shared mutable state the language has.

It is not dynamic scoping: the values come from the FILE, never from the caller,
so a function called inside another does not see that one's locals. There is a
corpus case for exactly that, because it is the mistake this shape invites.

Each engine needed a different thing, and all three needed something:

  · The tree-walker swaps the entire scope stack away on every call, so by the
    time a function two frames down runs there is nothing left to read the file
    from. It now mirrors file-level writes into a map of their own — O(1) per
    top-level assignment, against cloning the scope stack on every call, which a
    program that calls in a loop would have paid every iteration.

  · The register VM already had the machinery for a module's shared state
    (`LoadGlobal`/`StoreGlobal`). A script's file variables get their own map
    with the other half of the contract: read from anywhere, written back only
    from `<main>`, so an assignment inside a function falls through to a local
    register and stays there.

  · `zymbol.js` collects the body's free names once per function and reads their
    values from the global scope at each call, copying them into the frame.

Three corpus files existed BECAUSE the direct call failed, and all three are
rewritten: two asserted the isolation, and `bugs/bug_l16_try_scope_restore.zy`
used it as a convenient way to make a function fail inside a `!?` and needed
another. The new rule is pinned in `corpus/functions/captura_del_archivo.zy`,
nine assertions identical in all three engines.

**It also cost 44% of `bench_recursion`, now recovered.** Knowing what a body
reads from outside itself walks the whole body AST, and the tree-walker did that
per CALL — so a recursive function re-derived its own answer on every
invocation: 2371 ms against a 1644 ms baseline. The set depends on the
DEFINITION alone, so it is computed once and cached against it, which is what
the JavaScript engine had been doing on the function object all along. Back to
1531 ms, *below* the baseline the capture work started from. The benchmark gate
is what caught it; nothing else would have.

**The homogeneity rule now covers the whole edit family**

Decision 15 says `[…]` is homogeneous **and gets checked**. It was checked on
the literal and on `$+`, and on none of `$++`, `$+[i]` or `[i]$~` — so a `[…]`
became heterogeneous with nobody declaring it and nobody complaining, in all
three engines, and `#?` then answered `##[`: a list nobody wrote. A `[…]` was
not homogeneous, it was homogeneous *when written* (REFERENCE L46).

    a = [1, 2]
    a $++ "tres"      // cannot append String to [Int]
    a $+[1] "x"       // cannot insert String to [Int]
    a[1]$~ "x"        // cannot write String to [Int]

One function decides for all four now, in each engine. The measurement is the
part worth keeping: 27 sites of `$+[i]` and 186 of `[i]$~` across 61 files of
the corpus and the applications, and **not one of them mixed types**. The only
file that stopped passing was the one written to document the hole.

`#[…]` still takes anything, Int and Float still mix at any depth, and the deep
form `m[i>j]$~ v` is not decided — the outer type says nothing about what lands
two levels down.

**The browser engine checks array homogeneity where the others do**

`[1, 2] $+ "x"` ran in the playground and failed outside it, and so did
`[[1], ["x"]]`. Both Rust engines refused them; `zymbol.js` decided element
types from scalar literals only, so it could not name a nested array's type and
had no check on `$+` at all. Same shape as DM-04 — the heterogeneous *literal*,
closed in v0.0.9 — one operation and one level of nesting later.

The checker now remembers an array's element type across an assignment, which is
what the real form needs: `a = [1, 2]` then `a $+ "x"` is the shape code has,
not a literal with an operator hanging off it. Int and Float still mix freely at
any depth, and a declared `#[…]` still takes anything. Pinned in
`reject/collections/07_append_mixes_array.zy` and `08_nested_literal_mixes.zy`.

**And the measuring found a hole all three share**, now REFERENCE L46: the rule
runs on the literal and on `$+`, and not on `$++`, `$+[i]` or `[i]$~`. Each of
those turns a `[…]` heterogeneous with nobody declaring it, in every engine, and
`#?` then answers `##[` — a list nobody wrote. Left open on purpose: closing it
newly rejects programs that run today, which is a decision rather than a parity
fix. The edges that *are* accepted are recorded in
`corpus/collections/homogeneidad_bordes.zy` so the hole has a shape.

**`##_` — the Unit literal, and `==` stops constraining a parameter**

```zymbol
es_nulo(v) { <~ v == ##_ }        // the question, finally writable
```

Unit was the ONLY type in the language whose value could not be written. It is
reachable everywhere — a function without `<~` returns it, `json::decode("null")`
produces it, a `NULL` column out of `std/db` arrives as it, `io::write` answers
with it — and there was no way to name what had arrived. Exactly the shape the
empty dictionary had before `#()`: a value a program can hold and cannot spell.

No new mark. `##_` was already Unit's type symbol and already the "any kind"
mark in `:! ##_`, and both are the reading `_` has in all of its eight other
positions: the one that is not specified. Unit has one value, so naming the type
and naming the value cannot be told apart and need not be. It is one token in
all three engines now, in both positions.

**What forced it** is that the workaround was wrong, and wrong in a way that
looked right. Asking "did this column arrive NULL" meant taking `#?` apart, and
the obvious field to read is the count — which is **0 for four values**: Unit,
`""`, `[]` and `#()`. ZyBank's `es_nulo("")` answered that the column was NULL,
and `movimientos.glosa` is a TEXT column where `''` is an everyday value. When
the right way to ask a question does not exist, the way each program invents
resembles it closely enough to pass the tests anybody thinks of.

**`==` no longer constrains a parameter's type**, which the literal made
unavoidable and which was already wrong on its own:

```zymbol
es_cinco(v) { <~ v == 5 }
>> es_cinco("hola") ¶       // was: error: argument 1 has type String
>> ("hola" == 5) ¶          // one line away: #0
```

Equality never coerces — `"5" == 5` is `#0`, and REFERENCE says so — so a
parameter compared against a known type can still be any type. Both Rust engines
refused a correct program and the browser engine ran it: the same shape as
ERROR-ZYB-005, and invisible for the same reason — a divergence that *rejects*
rather than mis-runs prints nothing for a golden to compare. Ordering keeps its
constraint: `<`, `>`, `<=`, `>=` do fail at run time when a number meets text.

**Three more divergences closed on the way**, all found by measuring rather than
by a suite (`ZyBank/TIPOS.md` § 6):

- `Unit == Unit` was `#0` in the register VM — a Unit was not equal to itself.
  `cmp_direct` had no `Unit` arm, the fourth to go missing from that function
  after `Array` (DM-02), `NamedTuple` (DM-22) and `Function` (BUG-ZYB-012).
- Juxtaposing a Unit built `"()"` in the VM and `""` in the other two. A
  standalone Unit is nothing and only a nested one is `()`; the VM's
  string-building path used the nested form for both.
- `f#?` on a NAMED function answered `##_` in both Rust engines — it called a
  function Unit — while `g = f` then `g#?` answered `##(), 2`. Each engine
  carried a special case that returned Unit metadata for an identifier it could
  not find, "so variable existence can be checked". The case is unreachable: an
  undefined name is refused by the analyzer before anything runs. What it did
  reach was a named function, which is not a variable. All three are gone.

Cases in `corpus/collections/unidad_literal.zy`. Found by ZyBank (GAP-ZYB-009).

**`==` on a function is identity**

```zymbol
uno(x) { <~ x + 1 }
dos(x) { <~ x + 1 }     // el mismo cuerpo, otra función
a = uno
>> (a == uno) ¶         // #1
>> (uno == dos) ¶       // #0
```

Two names for one function are equal; two functions with the same body are not.
It is what Python, JavaScript and Rust answer about a function reference, and
what the language had never decided.

Both Rust engines answered `#0` to every comparison between two functions,
including a function against **itself** — a thing that is not equal to itself.
`zymbol.js` answered `#1` to every one of them, a named function against a
lambda included, because its fallback compared `a.v === b.v` and a function has
no `v`: two `undefined`s. It looked right on the only case anybody had tried and
was wrong on the rest.

Neither had been decided and nothing documented it. What kept it invisible is
worth writing down: `zyq consensus` compares what programs print, and **no
corpus file compared two functions**. The divergence was not hidden — it was
somewhere nobody had looked, which is the other way a green gate means nothing.

Identity, and not structure. A named function is the definition it came from: it
is turned into a value afresh on every lookup, with new captures and a cloned
body, so the value carries the `Rc<FunctionDef>` it was built from and two
lookups agree. A lambda is the *evaluation* that made it, so one written inside
a loop is a new function each turn, each closing over its own values and each
equal to itself alone. In the register VM the same two answers fall out of the
function index and, for a closure, the captured-upvalue `Rc`.

The VM needed the arm in **two** places, `Value::equals` and `cmp_direct`,
because its two dispatch loops reach equality through different doors — the same
shape as the missing `Array` arm that was DM-02. Found by ZyBank while retiring
GAP-ZYB-005 (BUG-ZYB-012); pinned in
`corpus/functions/igualdad_de_funciones.zy`.

**`##(` and `##[` — `#?` can tell the four collections apart**

```text
[1, 2]      ##]   array          (1, 2)      ##)   tuple
#[1, "a"]   ##[   list           #(a: 1)     ##(   dictionary
```

The rule: the unmarked collection takes the **closing** delimiter and the marked
one takes the **opening** delimiter. It is the literal's own mark with a `#` in
front, which is what the mark already meant.

`##)` had meant both the tuple and the dictionary, deliberately, from when the
dictionary was called a named tuple and spelled `(a: 1)`. Two things in this
release ended that: `#(…)` made them different to write, and `#()` made them
different values — one takes `d["k"]$~ v` and the other answers *tuples are
immutable*. A type symbol that cannot separate them lies to every generic
function that asks, and there was no other way to ask.

`##(` is a **type**, so it is what a dictionary is called everywhere a type is
named, error messages included: `array pattern '[ … ]' requires an array, got
##(`. Note that `##()` — with the closing parenthesis — remains the *named
function*, as it has been since v0.0.4.

`##[` is a **reading**, not a type. `#[…]` and `[…]` are one type by decision 15,
so that `json::decode`'s heterogeneous array had somewhere to land, and the mark
on the literal is a compile-time declaration that leaves no trace: `[1, 2]` and
`#[1, 2]` are still equal. So the mix is read from what the array **holds when
asked** — which is also the question a caller has. An array out of
`json::decode` answers `##[` with no mark written anywhere in the program, and
`#[1, "dos"]$-[2]` answers `##]`, because one Int is not a mix. Elements are
compared by their own base type, so an array of arrays is uniform whatever those
inner arrays hold: the answer describes one level.

Ten sites across the two Rust engines had each written the symbol table out by
hand, two of them the same twenty lines of the register VM copied twice — which
is how `##)` came to mean two things long after they stopped being one. The
table is now `zymbol-common::typesym`, which every engine reads, and the VM's
duplicated `#?` block is one function. Three goldens moved, each of them a place
that had asserted the old rule.

**`std/time` — the clock and the civil calendar**

```zymbol
<# std/time => t
ahora = t::now()                                  // milliseconds since the epoch, UTC
>> t::today() ¶                                   // 2026-08-23
>> t::format(ahora, "%F %T %z", "-0400") ¶
>> t::format(t::add(ahora, -30, "day"), "%F") ¶   // the last thirty days
>> t::diff(vence, ahora, "day") ¶                 // how many days overdue
```

Until now the date came from outside the language, `<\ "date +%F" \>`. That is not on
Windows — which is exactly the platform where `std/db` *is* included, so the application
that most needs a database was the one that could least get a date — is not in a browser at
all, needs `#09#` forced before every call because otherwise the shell answers in whatever
script the numeral mode selected and stops being ISO 8601, and answers nothing beyond "what
day is it": *the last thirty days* cannot be asked of a string. Found by ZyBank
(GAP-ZYB-002), where every ledger entry is a date.

Seven functions: `now`, `today`, `parts`, `of`, `format`, `add`, `diff`. An **instant** is
milliseconds since 1970-01-01T00:00:00Z and is always UTC; a **date** is a *reading* of an
instant, and there is no reading without saying where the reader stands, so every function
takes an optional trailing zone — `"UTC"` (the default), `"local"`, or a fixed `"+1000"` /
`"-0400"`. Milliseconds and not nanoseconds because an epoch in nanoseconds is ~1.7e18 and
the integer is ±(2⁵³−1); `zyquality/bench/lib_time.zy` had documented that since v0.0.7.

**Below a day it is duration, from a day up it is calendar.** A minute is always 60 000
milliseconds and a day is not always 86 400 000: a zone that observes daylight saving has
one 23-hour day and one 25-hour day a year. `add(e, 1, "day", "local")` across the change
gives the same wall clock 23 hours later, which is what a person means by "tomorrow"; a
month lands on the same day of the month or on the last one there is, so 31 January + 1
month is 28 February. `diff` counts whole units toward zero.

**The digits are always ASCII**, which is the third of the shell's four problems answered
directly: `format` and `today` do not follow the numeral mode, because a date is the one
piece of text a program writes for a machine to read back and `२०२६-०८-२३` is not ISO 8601.
A date for a person is built from `parts`, whose numbers do follow it.

A date that does not exist — the 30th of February, month 13 — is a soft `##Time`, not a
crash: dates arrive from forms, files and database columns, and that is data. A wrong
argument type stays hard.

The calendar itself (Howard Hinnant's era algorithms, exact over the proleptic Gregorian
calendar) lives in `zymbol-intrinsics` and is shared by the tree-walker and the register
VM, rather than written twice as `std/term` is: two engines can be kept agreeing about a
padding rule by reading them side by side, and cannot be kept agreeing about leap years.
`zymbol.js` ports it a third time rather than delegating to `Date`, which rolls 2026-13-01
over into 2027 instead of refusing it. The three engines agree byte for byte, including
across a daylight-saving boundary. The crate's one dependency, `time`, is used for a single
thing no `std` API offers: reading the machine's own zone — and it fails rather than
guessing, because a wrong date is worse than a caught error.

Cases in `corpus/stdlib/stdlib_time.zy` (deterministic: every instant is built) and
`corpus/stdlib/stdlib_time_clock.zy`, which puts a *clock* in a corpus that decides by
comparing output — by printing only what has to hold whatever the answer was.

**`() -> body` — a zero-parameter lambda**

```zymbol
answer = () -> { <~ 42 }
acciones = [() -> 1, () -> 2]
```

It already ran in `zymbol.js` and zyml; the tree-walker and the VM rejected it at parse
time, and the EBNF sided with them. Nothing had chosen that limit — `parse_lambda` already
built an empty parameter list for the shape, and only `is_lambda_start` refused to hand it
the input. `()` is unambiguous: there is no empty tuple, and a call's parentheses always
follow a callable. Grammar widened, all four engines agree. See REFERENCE.md L30 and
`tests/lambdas/29_zero_param_thunk.zy`.

### Fixed

**Unused-variable warnings came out in a different order on every run**

`generate_diagnostics` sorted by `(line, column)` over a `HashMap`'s values.
Rust randomizes that iteration order per process and `sort_by_key` is stable, so
any two variables sharing a position kept the random order — and one statement
declaring several names gives them all the same span: `(a, b, c) = t9` is one
position for three variables.

No corpus golden captures a warning order, so nothing saw it there. The
formatter's P3 property compares `2>&1`, so it saw it as an intermittent
`fmt` regression on `collections/33_destructure_absorb.zy` — blaming the
formatter for a shuffle it had not caused. The harness's nondeterminism guard
re-runs the original once, which is not enough when the shuffle is a coin flip.

The name now breaks the tie, so the order is total and deterministic. Giving
each destructured name a span of its own is the better fix and is not done: it
would also put the diagnostic's caret on the name instead of the statement.

**A module could not hold a collection**

`tabla = #(es: "hola", en: "hi")` and `LADOS := [10, 20, 30]` in a module body were
E013, "variable initializer in module must be a literal". A collection literal *is* a
literal — it names a value, it does not compute one — but `is_literal_expr` matched
`Expr::Literal` and a signed literal and nothing else, a rule written before the
collections were what they are now.

The cost was structural. A module is the language's only unit of shared state, so with
tables locked out of it, the four game applications wrote their translation catalogues
as `??` chains inside a function: 455 branches in zy-GO, 394 in Chaturanga, 96 in
Hov veS, 68 in Serpiente, each with a hand-maintained list of its own keys beside it,
because a `??` chain cannot be asked what it contains. The dictionary's computed key,
`$?` and `@ k:d` made the table expressible in this release; E013 was what still kept
it out of the only place it could live.

`zymbol.js` never had the restriction — it checks the *shape* of a module statement and
never looks at the initializer — so this was a live three-engine divergence that no
suite could see: no corpus file put a collection in a module, because two engines out
of three refused to parse one.

The same blind spot hid the opposite error: `zymbol.js` checked the statement's *type*
and never the value, so it was also accepting `x = 1 + 2` and `t = json::decode(raw)` and
running them. It applies the same rule now, worded identically, and the form is in
`reject/modules/02_computed_module_initializer.zy`.

The rule is now recursive: an array, a positional tuple and a dictionary are literals
when every element is, so a dictionary of dictionaries — a decoded JSON object's shape —
is one initializer. Anything that computes is E013 as before, at any depth. The VM
needed the machinery and not just the permission: `ModuleConst` and `GlobalInit` were
scalar-only enums, and the four sites that turn a module constant into bytecode each
emitted one `Load*`; they now share one emitter, since a collection needs a sequence and
four hand-written copies of it could not stay in agreement. See REFERENCE.md L41 and
`corpus/modules_scope/module_collection_state.zy`.

**A module function call copied the whole module's state**

Entering a module function cloned the entire `LoadedModule` — every value in it, deep,
including a `constants` map the path never reads — and then cloned every module variable
again into the frame, named by the body or not. Invisible while module state could only
be a scalar; the moment a table could live in a module (above), the cost of a call became
proportional to the biggest thing in the module rather than to what the function touches.
Measured on 20 000 calls with a sixty-key table: 309 ms → 26 ms for a function that never
names it, 502 ms → 395 ms for the accessor that does.

Only what the frame needs is taken out of the module now, and only the bindings the body
actually names are injected — from the same exhaustive mention walk auto-free uses,
computed once per body. The tree-walker still copies a table into the one function that
reads it, because its collections are not reference counted; the register VM reads its
globals in place and is 10–20× faster on the same programs. See REFERENCE.md L44 and
`corpus/modules_scope/module_state_mentions.zy`.

**A parameter used as a dictionary key was declared an Int**

`busca(d, k) { <~ d[k] }` ran correctly in every engine and was refused by `zymbol
check`: "argument 2 has type String, but function 'busca' expects Int". The constraint
collector had one rule for the bracket — *if indexing with a param, it should be Int* —
from before the dictionary had a computed key. The bracket is two operations under one
sign, and only the receiver says which: a position in an array, a string or a positional
tuple is an Int; a key in a dictionary is a String.

The constraint follows the receiver now, and constrains nothing where the receiver is
unknown — the safe direction, since the index is still checked against its receiver at
the use site. It gained a diagnostic as well: an Int where a dictionary key belongs is
refused before the program runs, where it used to be accepted and fail at run time with
a different message in each engine. See REFERENCE.md L42 and
`corpus/collections/41_dict_key_parameter.zy`.

**`zymbol fmt` refused every file that marks an output argument**

L36 put the output mark at the call site, `f(x<~)`, and the formatter was never taught
to print it: the mark is `out_args` on the call node, not part of the argument
expression, so formatting dropped it and the safety gate refused the file rather than
write a different program. Fail-closed worked — nothing was corrupted — but `zymbol fmt`
stopped working on nine corpus files and on every application file that passes an
argument by output, silently, because a refusal to format is only visible to whoever was
formatting. The mark became *required* in this same release, so every file that has one
is recent.

The same run surfaced a second gap: an overflowing float literal (`1.0e400`) is already
`inf` by the time the lexer is done, and `{:e}` prints that as `inf`, which reads back as
an identifier. Any overflowing literal produces exactly that value, so `1.0e400` is now
what the formatter writes for it. NaN is left refused on purpose — no literal produces
one. Formatter suite: 9 P1 failures → 0. See REFERENCE.md L43.

**`zymbol fmt` wrote two spaces after a block lambda's arrow**

Every `x -> { … }` came out `x ->  { … }`. `format_block` supplies its own leading space and
the arrow wrote one too, so they added up; in brace-next-line mode the same space landed at
end of line instead. Cosmetic, and invisible to `fmt_property.sh` — P1 reparse, P2
idempotence, P3 semantics and P4 comments all survive a stray space, which is how it sat
there unnoticed. The arrow now writes its trailing space only for an expression body.
Three unit tests hold it, including one that fails on any line ending in whitespace.

**The browser engine checks argument counts**

v0.0.8 made a wrong argument count fatal in the Rust engines and left `zymbol.js` alone, so
`math::sqrt(4.0, 9.0)` printed `2` in the playground and was refused outright by the CLI —
the same program, two answers, on the tool a visitor reaches for first. Five of the ten
CLI ↔ browser parity failures were this one gap.

All three call forms are checked now. `std/` arities ship with the engine as a copy of
`zymbol-common::stdlib`, and `web/tests/test_check.mjs` compares that copy against the Rust
source on every run, so it cannot drift unnoticed. User-module arities come from whoever has
the resolver: `moduleAritiesFor` reads the imported modules and
`checkSource(src, {moduleArities})` receives the table — the same split as `module_arities`
/ `set_module_arities` in Rust. Parity: 527/537 → 533/538. See REFERENCE.md L31.

**`@!`, `@>` and labelled jumps are checked before anything runs**

Nothing verified that a break had a loop to break, or that `@:outer!` named a loop that
enclosed it, and the four engines improvised four different answers. Given
`@:outer i:1..3 { >> i ¶  @:nope! }`, the tree-walker printed `i=1`, unwound *every*
enclosing loop and carried on; the VM refused to compile; `zymbol.js` unwound every loop
and ended the program; zyml raised at run time. Three of the four were silent, and
`zymbol check` said nothing in any case.

No pairwise parity suite could see this — `vm_compare.sh` covers tree-walker/VM,
`web/tests/test_runner.mjs` covers CLI/browser, `zyml/tests/parity.sh` covers CLI/zyml, and
each pair contains at most two of the four answers. `tests/scripts/engine_compare.sh` is
new and runs a file through all four at once.

A label is lexical on both sides, so it is now a semantic error:
`crates/zymbol-semantic/src/loop_context.rs`, fatal in `check`, `run` and `build`, in every
engine, and underlined in the editor as you type. A function or lambda body is a boundary —
`f() { @! }` is an error however its call sites are nested, which the VM and zyml already
assumed. `cfg.rs` had resolved labels this way since it was written; its `build_break` still
carries the comment "should be caught by semantic analysis".

`@~` is deliberately not covered. `SYMBOLS.md` and `REFERENCE.md` described it as loop-only
by inheritance from the `@` prefix; no engine ever enforced that and none should, since a
pause does not act on control flow. The documentation was corrected instead.

See REFERENCE.md L29 and `tests/loops/labels/` (9 cases, four engines in agreement).
Zero false positives across the workspace's 1080 `.zy` files.

**Argument counts are checked on every call form**

`f("a","b")` was reported; the same mistake written `m::f("a","b")` was not, and neither
was `math::sqrt(4.0, 9.0)` — even though every `std/` function's arity was already
recorded and never read. The two engines then disagreed: the tree-walker raised, while
the VM did not check at all, copying a surplus argument over one of the callee's own
registers and continuing with corrupted state. A mismatch is now a semantic error,
fatal before execution, in `check`, `run` and `build` alike, and in both engines.
See REFERENCE.md L28 and `tests/arity/`.

**Windows: the runtime's POSIX assumptions**

Eleven findings, six of which Linux could never have surfaced and three of which were
in the test suite itself — which is why the suite reported a healthy build right up to
the moment a user tried to run it. Full record in [WINDOWS_V009.md](WINDOWS_V009.md).

### Changed — the collections

The three collections were redesigned as one piece rather than three, and the
whole of it is set down in `zymbol-design/COLLECTIONS.md`, which is the point
of record. What follows is the summary; the reasoning, the measurements and the
rejected alternatives are there.

**The indexed assignment is withdrawn.** `arr[i] = v`, `m[i][j] = v` and
`d["k"] = v` are errors in all three collections. `=` means "this NAME now holds
this value", and `arr[2] = 99` names nothing: it reaches inside a structure and
changes a part. Two different operations under one sign.

```zymbol
arr[2] = 99      // error: indexed assignment does not exist
arr[2]$~ 99      // the form that exists
```

**The chained index is refused for reading too.** `m[2][3]` is
`chained index does not exist: 'm[…][…]' is not a form of Zymbol`, with
`help: nesting is navigated with '>', so this is 'm[i>j]'` — the same wording in
all three engines, from each parser, before anything runs.

```zymbol
>> m[2>3] ¶      // → 6
>> m[2][3] ¶     // error: chained index does not exist
```

The *write* had been withdrawn above; the read had been deprecated since v0.0.4
and refused by nothing. GUIDE.md said it "still parses" and that "a semantic
warning may be added in a future version", so the rule lived in the prose and in
no executable: the language had two spellings of one access and shipped nothing
that could tell them apart, which is the argument that closed the write.

It never gave a wrong answer — all three engines returned the same value for
`m[2][3]` as for `m[2>3]`, at every depth, on arrays, tuples and dictionaries.
What is withdrawn is the second spelling, not a defect.

Indexing something that is not itself an access is untouched, because it is one
bracket group and not a chain: `[1,2,3][2]`, `f()[2]`, and `m[[1>2]][1]`, where
the extraction builds a new collection before the index reaches it.

**The rule is about how an element is addressed, not about what is done with
it.** The chain is refused as soon as it is read, whatever follows the group:
`>> arr[1][1]`, `arr[1][1]$~ 0`, `x = arr[1][1]$~ 0`, `arr[1][1]$+ 5` and
`arr[1][1] = 0` are one rule and not five.

The first cut of this got that wrong. It let `$~` past so that
`d["x"]["y"]$~ 9` would keep printing *this edit has nothing to write into*, the
wording already recorded for `reject/collections/11` — and that exception opened
two doors: `arr[1][1]$~ 0` and `x = arr[1][1]$~ 0` both **have** somewhere to put
their result, so neither ever reached the edit refusal meant to catch them. They
returned `[0, 2, 3]` in all three engines and said nothing. Both are now
`reject/collections/14` and `15`, so the gate holds the door shut.

So `d["x"]["y"]$~ 9` now reports the chain instead, which is its first cause —
the edit has no destination *because* the brackets were chained.
`f()[1]$~ 5` (`reject/collections/12`) keeps *modifying requires a destination
with a name*: there is no chain there, only a call nothing holds.

Migration was 16 files across the corpus, the examples, the course and Zofia, and
`corpus/v0.0.4_review/nav_chained_deprecated.zy` — a case whose entire purpose
was to assert the chained read still worked — moved to
`reject/collections/13_lectura_encadenada.zy`.

**The rule of the result.** A `$` edit whose result is **used** builds and leaves
the original alone; one that **is** the whole statement modifies in place.

```zymbol
otro = arr$+ 4       // result used      → builds; arr untouched
arr$+ 4              // result discarded → modifies arr
```

The two cases are disjoint and are told apart by looking at the syntax, and
discarding the result has no other possible use: if you were going to throw it
away, you meant to modify. Before this, a bare `arr$+ 4` ran and did nothing at
all, with no warning, and `arr[2]$~ 99` as a statement did not even parse.

The order mattered: this had to exist before the indexed assignment could go, or
the language would have had no way to change an element. Migration was 107 sites
and every golden held afterwards.

**`#[…]` — an array whose mix of element types is declared.** Same type as
`[…]` — `#?` answers `##]` for both — so `json::decode`'s heterogeneous array
finally has a spelling. `[…]` stays checked; a homogeneous `#[…]` warns.

**The named tuple is the dictionary**, and the vocabulary follows: a tuple is
immutable by definition and this is not. `(1, 2)` is a positional tuple and
`#(a: 1)` is a dictionary. It gained computed keys (`d[k]`), key insertion,
`d$? "k"`, `d$-["k"]`, `@ k:d` over keys, and `##Key` on an absent one — six
pieces, each of which alone was enough to keep a JSON built piece by piece from
being built at all.

**`#(…)` — the dictionary has a notation of its own**, and the bare `(a: 1)` is
refused. The two used to share the parentheses and differ only by the colon,
which COLLECTIONS.md accepted deliberately: the alternative was a notation of its
own, and `{}` is the block delimiter of the entire language.

What forced it was the **empty** one. `()` would have to be both the empty tuple
and the empty dictionary, and they are not the same value: one takes `d["k"]$~ v`
and the other answers *tuples are immutable*. The empty dictionary was reachable
— take the only key out of `#(a: 1)` and `$#` is 0 — and could not be written, so
every program that filled one at run time started it with an invented key and
removed it afterwards.

```zymbol
d = #(a: 1, b: 2)
v = #()                                   // the empty one, now writable
c = #("gasto.alimentación": "Alimentación")   // a key an identifier cannot be
#(a: uno, b: dos) = d                     // the pattern spells it the same way
```

`#` is the meta/type mark, the same one `#[…]` uses to declare an array's mix:
saying which of the two a pair of parentheses opens is a statement about its
type. **Keys may be strings** as well as bare names — `d["gasto.alimentación"]$~ v`
always added such a key and only the literal could not spell it, which left out
exactly the keys a program needs: the ones stored in a database, the ones from
JSON, the ones carrying a domain prefix. Both spellings would have been worse
than either, so the bare form is an error; 276 literals were migrated across the
corpus, the applications and the examples. Found by ZyBank (GAP-ZYB-003 and
GAP-ZYB-004). See `corpus/collections/dict_marcado.zy` and
`reject/collections/06_dict_sin_marca.zy`.

Its whole positional family went with `d[2]`: `d[-1]`, `d[2]$~ v`, `d$-[2]`,
`d$[1:2]`. In a mutable dictionary a position is not a stable address, and a
positional *write* is strictly worse than a positional read — it corrupts data
rather than returning the wrong value. This is Python's position: `dict` has no
indexing and no slicing, and the slice gets no key-based replacement.

**A pattern where a name goes.** `@ (k, v):pares { … }` binds each element as
`(k, v) = par` would, because it is the same pattern language; it removes a line
whose only job was to unpack. And `_` discards a position in the tuple pattern as
it already did in the array one.

**Only one `*rest` per pattern.** Two are ambiguous by definition, and the three
engines invented three different splits — one of them returning an element twice.

### Changed — diagnostics

**The brace escape is symmetric.** `\{` and `\}` are the literal braces, and a
brace that is neither escaped nor part of an interpolation is an error on either
side. `"\{\"n\":1}"` used to print happily while the same JSON with neither
escape was refused. GUIDE.md had documented the symmetric form all along; the
implementation was what disagreed.

**`x#?` requires its operand to exist.** Asking a variable its type is not an
exception to "defined before use". `infer_expr` matched `Expr::TypeMetadata(_)`
and returned the tuple type without inferring the operand, so the name was never
looked up — which is why the LSP flagged `user_choice#?` in the editor while
`zymbol check` said "No errors or warnings". This retires the `("##_", 0, ())`
answer for an uncreated name.

**`zymbol run` warns like `zymbol check`.** The def-use pass ran only in `check`,
so `@ i:1..3 { … }` warned about `i` there and in the playground and said nothing
on `run`.

**Diagnostics stop naming the engine.** `VM compile error:` is now `error:`, and
`type error: expected Int, got String` on an arithmetic operand is the
tree-walker's `+ is arithmetic only — use juxtaposition`. A reader is told what
the language refuses, not which of its three implementations noticed.

### Fixed — two defects the comparison surfaced

**One bad line reported 22 errors.** Parser recovery advanced by a single token
after a failed statement, so the tail of the refused line was parsed as code and
each fragment raised its own `unexpected token: X` with a `help:` listing every
statement keyword. Only the first was real. Recovery now skips the statement;
regenerating the goldens deleted 386 lines and added 4.

**Diagnostics came out in HashMap order.** `get_ambiguous_variables()` walks a
HashMap, so the same file reported `'k'` before `'w'` on one run and after it on
the next. Harmless while only `check` printed them; the moment `run` did too,
every differential comparison began to flap — the formatter audit reported the
same failure count twice with different files among them. Both call sites sort by
source position now.

**`zymbol fmt` refused any file using `#[…]` or `@ (k, v):x`.** The safety gate
declining to print `[…]` for `#[…]` — a different program, since the homogeneity
check applies to one and not the other — rather than write something untrue.

### Documentation

`zymbol-design/COLLECTIONS.md` is new: one document for the three collections,
the rules that govern them, and why each was decided the way it was.

The grammar and the spec had drifted from the implementation. `zymbol-lang.ebnf` was
still describing v0.0.7: or-patterns and juxtaposition inside delimited positions had
landed in v0.0.8 without being written down, so the normative grammar rejected programs
the implementation runs. Both corrected, and the test counts quoted across README,
GUIDE, ARCHITECTURE and CLAUDE.md were re-measured rather than carried forward.

---

## [0.0.8] — 2026-08-02

Memory-model debt release: every divergence found by the design-vs-implementation
audit in `zymbol-design/MEMORY_MODEL.md` is resolved — findings MM-1 … MM-9 plus
the two VM parity bugs (MM-10, MM-11) discovered while verifying the fixes. Three
validation projects written in Zymbol (zy-GO, zy-Serpiente, zyKlingonGalaxy) contributed
the rest: HLZ-001 … HLZ-011, HLZ-SRP-001 and HLZ-KL-001 are findings from writing real
applications, not from unit tests.

Measured on the branch: **936 unit tests**, **536/536 TW/VM parity**, **523/525 golden**,
formatter property suite **600 PASS / 0 FAIL** with no regressions against the baseline.
The two golden failures are stale hand-written `.expected` fixtures, not interpreter
regressions — see [IMPL_V008.md](IMPL_V008.md) § E.1. The one remaining piece of known
debt is § E.3: the browser interpreter is behind the Rust engines on **seven** cases — six
v0.0.8 fixes with no counterpart there yet, plus one float-literal precision bug that
predates this release and was only found once the playground's examples became real files
on disk.

### Added

**Automatic destruction at last use (auto-free) — both engines, always on**
- A variable's memory is released right after the statement containing its
  last use, instead of at scope end. Invisible by design: it never changes a
  correct program's behavior — it only lowers peak memory (measured: a script
  holding two sequential 30 MB strings peaks at ~64 MB instead of ~94 MB in
  the tree-walker).
- New purely lexical, conservative last-use analysis
  (`zymbol_semantic::last_use`): a region is a flat statement sequence
  (top-level program or a named function body); mentions are collected from
  the whole statement subtree — nested blocks, loop bodies, lambda bodies
  (capture happens at the statement containing the lambda), `{var}` string
  interpolations (verbatim, mirroring the runtime resolver), and input
  prompts. The `Expr` walker is exhaustive (no `_` arm), so future syntax
  additions fail compilation until their mention rules are reviewed.
- Never auto-freed (conservative exclusions): constants, hot names
  (`x°`/`°x`), `_`-prefixed names, module-level bindings, output/mutable
  parameters, and free variables of named functions used as first-class
  values. Normal parameters and region-level locals are candidates.
- Tree-walker: per-body schedules stored in `FunctionDef::Zymbol::auto_free`
  and applied by `execute_body_scheduled`; destruction is skipped while
  control flow is pending (frame/loop teardown owns those paths).
  Auto-destroyed names live in a frame-local `auto_dead_variables` set: using
  one (impossible in a correct program) raises a distinctive
  `internal: use after auto-destruction` error — including from string
  interpolation, which otherwise silently prints `{var}`.
- VM: the compiler emits `LoadUnit` on the variable's register after its
  last-use statement (same analysis, per module context). Known limitation:
  expression temporaries may retain a value until their register is
  overwritten, so the VM's peak-memory win is currently smaller than the
  tree-walker's.
- The previously dead wiring (`set_destruction_schedule`, `statement_index`)
  was removed; `zymbol check`'s ambiguous-lifetime warnings (old def-use
  analyzer) are unchanged.
- Verified when it landed: 847 unit tests (12 new analyzer + 2 interpreter),
  519/519 TW/VM parity, 503/503 golden, 89/89 GUIDE examples, benchmark gate
  14/14 with no regressions. (Counts at that commit — the release totals are in
  the header above.)

**`std/term` — terminal display metrics (both engines)**

- New stdlib module with five functions: `width`, `pad_left`, `pad_right`,
  `center`, `truncate`. Width is measured in **terminal columns**, not grapheme
  count — CJK ideographs, kana, hangul and most emoji occupy two columns each,
  so `"手番"$#` is `2` but `term::width("手番")` is `4`.
- The boundary is deliberate: `std/term` answers a question about the *screen*.
  Everything that operates on a string's *content* — split (`$/`), slice
  (`$[..]`), replace (`$~~`), repeat (`$*`), join, trim — is (or will be) a
  language symbol and never enters this module. Naming it `term` rather than
  `text` keeps that line visible.
- Column widths come from the `unicode-width` tables over grapheme clusters
  (`unicode-segmentation`), so a multi-code-point cluster is measured as one
  unit and `truncate` never splits a wide glyph. `pad_*`/`center` pad with
  spaces to an exact column count and leave already-wide strings untouched;
  `center` gives a spare column to the right. Motivated by zy-GO, which carried
  a hand-maintained ~40-range East Asian width table inside the game
  (`表示/文字.zy`) — now replaced by this module.

**`##!` on a `Char` yields its Unicode code point**

- `##!'A'` is `65`, `##!'あ'` is `12354`. This is the only direct Char→Int
  route (the previous workaround was inverting a base literal, `0d|c|`, and
  stripping the `0d` prefix), and it makes characters classifiable by range —
  `Char` is otherwise neither comparable nor castable. `###` is unchanged;
  a Char has no fractional part, so only the truncating cast was extended.
- Regression: `tests/casts/06_char_to_int.zy` and `tests/stdlib/stdlib_term.zy`
  (both TW == VM), plus four unit tests over the pure width/pad/center/truncate
  helpers.

**Match or-patterns — `p1 || p2` alternatives in a `??` arm (both engines)**

- An arm's pattern can now be a `||`-separated chain: `'p' || 'P' => { ... }`
  matches if any alternative matches. Alternatives are tested left to right
  and the first one that matches wins.
- Alternatives combine any pattern kind, not just literals — range, comparison,
  ident and list patterns all mix freely in one arm: `1..10 || 20..30`,
  `< 0 || > 100`, `1 || expected || 9`, `["run", _] || ["build", _]`.
- New `Pattern::Or(Vec<Pattern>, Span)` variant
  (`crates/zymbol-ast/src/match_stmt.rs`). `||` is recognised only at the top
  level of an arm — list elements stay primary patterns, so `[1, 2]` is never
  ambiguous with two alternatives.
- Requested directly against `GO/対局.zy`, whose key-handling arms only
  accepted the lowercase letter (`'p'`) and silently ignored the uppercase
  one; `['p', 'P']` (list containment) already covered that one case, but had
  no equivalent for non-literal patterns.
- VM: `compile_match_expr` was refactored into a recursive
  `emit_pattern_test` that returns `(skip_patches, to_body_patches)` instead
  of emitting the arm body inline per pattern kind — the `Or` case chains
  this helper across alternatives, patching the last one's failure to skip
  the whole arm and every earlier one's success to jump to the body.
- Mirrored in the browser interpreter (`web/src/zymbol/zymbol.js`):
  `parseMatchPattern` wraps `parseMatchPatternPrimary` with the same
  top-level-only `||` chaining, and `matchPattern`'s new `'or'` case tests
  alternatives left to right.
- Regression: `tests/match/16_or_pattern_basic.zy`,
  `tests/match/17_or_pattern_mixed.zy`, `tests/match/18_or_pattern_block.zy`
  (all TW == VM). Verified byte-identical against the JS mirror as well.

**Zymbol Packages (`.zyp`) — one file for a multi-file program**

- New `zymbol package` and `.zyp` support in `zymbol run`, backed by a new
  `zymbol-package` crate. A `.zyp` is a ZIP archive of **source**, not a
  compiled binary: `zyp.toml` (manifest), `zyp.json` (the same manifest
  pre-serialized so the web playground never parses TOML), and the packaged
  `.zy` tree under `src/`. Unrelated to `zymbol build`/`zymbol-standalone`,
  which produces a native executable — neither feature depends on the other.

  ```bash
  zymbol package DIR --script main.zy -o out.zyp   # build the archive
  zymbol package DIR --script main.zy --dry-run    # closure + warnings, writes nothing
  zymbol run out.zyp                               # run it
  zymbol run out.zyp --script 囲碁 --tw            # pick an entry, force an engine
  ```

- The manifest declares one or more `[[script]]` entries (`name`, `path`,
  `default`, `desc`) and `package.engine`, a semver *requirement*. Always write
  `engine = ">=0.0.8"`: a bare `"0.0.8"` is a caret requirement, which pre-1.0
  matches only that exact version and would break on every patch release.
  `zymbol package` always synthesizes the `>=` form.
- **Closure computation is strict**: `compute_closure` walks module imports and
  `</ file.zy />` targets from the declared scripts; a `.zy` file that is
  neither listed nor reachable is never packaged. **Packaging is permissive**:
  anything unresolvable statically — an absolute import, a `<\ shell \>`, a
  parse error — becomes a warning (`W001`–`W011`) rather than a hard failure,
  so `--dry-run` always produces something the author can inspect. The one hard
  error is a `[[script]]` that turns out to be a module file: a package whose
  entry point can't run isn't permissive, it's broken.
- **`zymbol run pkg.zyp` extracts to an ephemeral temp dir and never `chdir`s.**
  Code is read from the temp dir, but a script's own `std/io` writes (relative
  paths) still land in the user's real working directory, because they resolve
  against the process's actual cwd. That asymmetry is the point of ephemeral
  extraction: the code is disposable, the data the script writes is not.
  `--keep-temp` retains the directory and prints its path for debugging.
- Default engine for a `.zyp` is the **VM**; loose `.zy` files still default to
  the tree-walker, so nothing changes for existing scripts. Precedence:
  `--tw` > `--vm` > manifest `mode` > VM.
- Security: ZIP entry names and `[[script]].path` go through one lexical rule
  (`path_safety`) — no `..`, no absolute prefix, no backslash, no NUL, no drive
  letter — checked at manifest parse time, again at extraction, and once more at
  write time. A `[[script]].path` of `../../elsewhere.zy` previously escaped the
  extraction directory and got arbitrary source on the user's disk read and run.
  Per-entry and total decompressed size are capped at 100 MiB against zip bombs.
- The writer is deterministic: fixed 1980-01-01 timestamps and fixed entry
  order, so the same source tree always produces a byte-identical archive and a
  `.zyp` can be verified by hash.
- Web: `web/src/zymbol/zyp.js` reads the ZIP by hand (central directory +
  `DecompressionStream('deflate-raw')`) — no bundler, no CDN, consistent with
  `web/`'s no-build-step policy. Loading a `.zyp` in the playground **mounts**
  the whole source tree (visible in the sidebar and to the module resolver,
  named by full relative path, e.g. `packages/go/核/盤.zy`) but **opens only
  one tab**, the default `[[script]]`; the manifest's scripts populate the
  picker next to ▶ Run.
- Tests: `crates/zymbol-package/tests/roundtrip.rs` plus unit tests over
  manifest validation, the pre-1.0 semver trap, path-traversal rejection, and
  closure/warning behavior. `web/tests/test_zyp.mjs` covers the browser reader
  and module resolver against fixtures it builds itself.

### Changed

**One shared module-path resolution rule — `ModulePath::resolve_from`**

- The tree-walker, the semantic analyzer and the VM compiler each carried their
  own copy of "given this import and this importing file, which file is it?".
  They agreed on the common case and diverged on the rest: `compile_import`
  ignored `is_absolute` and `home_relative`, so `<# /abs/path => x` and
  `<# ~/lib/x => x` resolved to a *different file* under `--vm` than under the
  tree-walker — silently, because both paths existed in a normal checkout.
- `ModulePath::resolve_from(&self, importer: &Path) -> PathBuf` is now the
  single rule, and all three call it. Adding a path form (or changing how one
  resolves) is one edit instead of three that can drift.
- Found while adding `.zyp` packaging, which needed a fourth consumer of the
  same rule for closure computation and would have inherited whichever copy it
  was written against.
- Regression: `tests/modules_scope/alias_shadowed_by_variable.zy` (TW == VM).

**`zymbol check` now checks the whole program, not just the named file**

- It followed no imports: a module that failed to parse or type-check was
  invisible until run time, so `check` returning clean meant nothing for any
  project organised in modules. It now walks imports transitively (stdlib
  excluded, cycles cut) and reports each module's errors at the module's own
  line, followed by `note: reached from <importer>`.
- Style warnings (unused variables, ambiguous lifetimes) deliberately stay with
  the file named on the command line — they are about the code you are editing,
  not about its dependencies.
- The LSP gets the same coverage through `ModuleIndex::set_module_errors`, plus
  a new `module-has-errors` diagnostic on the import line, so a broken
  dependency is visible in the editor at the place that pulls it in.

### Fixed

**`>>?` aborted in one engine and returned a size in the other when there was no terminal (found by the new package gate)**
- With output redirected, inside a container, or in CI, the tree-walker
  propagated the OS error from `crossterm::terminal::size()` while the VM
  already fell back to 80x24. Identical in a real terminal, which is why the
  parity suite reported a clean sweep for as long as it only ever ran in one.
- Both engines now fall back to the conventional `[24, 80]`, so a TUI program
  stays runnable when piped — it simply lays itself out for 80 columns. The
  behaviour was undocumented; [GUIDE.md](GUIDE.md) now states it.
- `std/term::width` is unaffected: it measures the display width of a string,
  not the terminal.

**Linux packages declared a glibc floor they did not honour (found by the new package gate)**
- `control.in` hard-coded `Depends: libc6 (>= 2.17)` and `zymbol.spec.in`
  `Requires: glibc >= 2.17`, while the binary needs whatever glibc built it — a
  binary runs on its build machine's glibc or newer, never older. `dpkg` would
  install the package on a system too old to run it, satisfying the declared
  dependency and then failing at exec with `version 'GLIBC_2.xx' not found`.
- `build-packages.sh` now derives the floor from the binary's own versioned
  symbols (`glibc_min_for`) for both formats. The Arch `PKGBUILD` keeps an
  unversioned `glibc`, correct for a rolling release.
- `verify-deb.sh` compares the declared floor against the binary's requirement
  **statically**, so it fails even when the verification container's glibc is new
  enough to mask the problem — which is the case in CI (`ubuntu-22.04` builds at
  2.35, `debian:12` verifies at 2.36).
- Supported floor is unchanged in practice: glibc 2.35, from the release builder.
  Older systems are served by the static musl binary.
- New `--binary PATH` in `build-packages.sh`, to package a binary that lives
  outside `target/` (a container build, for instance).

**A stdlib module the build does not include reported two different names (found by the new package gate)**
- `<# std/db` in a binary built `--no-default-features` — which is precisely what
  the Linux packages ship — produced `module not found: std/db` in the
  tree-walker and `module not found: std/db.zy` in the VM.
- Cause: `compile_import` handled stdlib paths it had entries for and let every
  other stdlib path fall through to file resolution, whose error formats
  `{}.zy`. A stdlib path has no file to resolve to — `ModulePath::resolve_from`
  returns `None` for it by contract — so the fallthrough could only ever produce
  a misspelt name. The tree-walker returns inside its stdlib branch
  (`load_stdlib_module`) and never reaches a file path; the compiler now does the
  same. Also affects a typo'd stdlib import (`<# std/mth`).
- Invisible to `vm_compare.sh` as normally run: the suite is measured with a
  full-featured binary, where `std/db` exists and the fallthrough is never taken.
  It surfaced only when the new release gate ran the suite against the installed
  `.deb`. See [packaging/verify/README.md](packaging/verify/README.md).
- Parity with the packaged binary is now 536/536, same as the development build.

**Findings from the zy-Serpiente and zyKlingonGalaxy i18n rework (HLZ-SRP-001, HLZ-KL-001)**

Rewriting the internationalization of the two older TUI games against
`zymbol-design/USERAPPI18N.md` surfaced two divergences. Both were found by
writing ordinary application code, and both were silent in one engine and
correct in the other or correct nowhere.

**HLZ-SRP-001 — a module function that wrote state and returned a value lost the write**
- In the tree-walker, `f() { v = "en"  <~ v }` returned `"en"` and left the
  module's `v` at its previous value. No error, no warning. The register VM was
  correct, which made it easy to miss: a program tested under `--vm` behaved,
  and the default engine did not.
- Cause: the MoveOrClone optimisation in `Statement::Return` moves a returned
  bare identifier out of scope instead of cloning it — O(1) for strings and
  arrays. The module-state write-back then looked the key up, found nothing, and
  read that as "this frame never touched it", so the mutation was dropped. Output
  parameters were already excluded from the move for the same reason (QW13); module
  state was not.
- Fix: `current_output_params` becomes `move_guard_names` and now holds both
  output parameters and the module variables injected into the frame. Both are
  read again after the return, so both are cloned rather than moved.
- The shape that triggered it is the natural one for a stateful API — "change
  this and tell me how it came out": a counter, a cursor, a locale rotator.
- Regression: `tests/modules_scope/mod_state_return.zy`, which writes state and
  returns it as a literal, an indexed value, a local, an unrelated value, and
  alongside an output parameter. It fails on the previous binary.

**HLZ-KL-001 — string interpolation rejected identifiers the lexer accepts**
- `"{x}"` validated the name with `is_alphanumeric()`, which is narrower than
  the identifier rule used everywhere else. Kanji are Unicode category `Lo` and
  passed; Private Use Area glyphs — pIqaD, the Klingon script zyKlingonGalaxy is
  written in — are category `Co` and did not. A program whose identifiers were
  valid in every other position could not interpolate them.
- The same narrower rule had been copied into two more places, with two more
  symptoms: the unused-variable analysis did not count an interpolation as a use
  of such a name, so it warned about variables the program does read; and the LSP's
  word-at-cursor and identifier-validity helpers did not recognise them, so hover
  and completion did not work in such a program.
- Fix: `Lexer::is_ident_start` and `Lexer::is_ident_continue` are now public and
  are the single definition. The lexer's interpolation loop, the semantic
  analyser's interpolation scan and the analyzer's three helpers all defer to
  them.
- Regression: `tests/i18n/interp_identificadores.zy` interpolates names in Latin,
  kanji, Hangul, Cyrillic, Greek, Devanagari, pIqaD (including the Klingon
  apostrophe) and an emoji, at top level and inside a module function.

**Numeral mode (`#d0d9#`) did not reach interpolation, juxtaposition, `$++` or `>>~`**
- `#०९#\n>> n ¶` printed Devanagari digits, but `#०९#\ny = "{n}"\n>> y ¶` still
  printed ASCII — the same value, through a different route to the screen,
  silently reverted to `0`–`9`. `Value::to_display_string()` (tree-walker) and
  `to_string_repr()`/`Display` (VM) are the generic value-to-text conversions
  used by string interpolation, juxtaposition (`"a" b`), `$++` and `>>~`; none
  of them has a numeral-mode field to read, since numeral-mode awareness had
  only ever been wired into `>>`'s own per-item formatting.
- Surfaced rebuilding zyKlingonGalaxy's HUD renderer: every score/delay/wave
  count is composed into a label string (`"H:" $+ mI'(n)`) that a generic
  centered-list helper then draws with `>>~` — a hand-written digit-by-digit
  pIqaD conversion existed specifically because no runtime path from a live
  `Int` to displayed text respected the active script except bare `>>`.
- Fix: every call site with `&self`/`&mut self` access to the active mode now
  routes Int/Float/Bool through the same numeral-aware conversion `>>` uses
  instead of the bare, context-free one — `value_to_concat_str` (juxtaposition
  and `$++`, tree-walker), `interpolate_string`, both `execute_output_pos`
  branches, and, in the VM, both copies each of `ConcatStr`, `ConcatBuild` and
  `BuildStr`, plus `PrintAt`. `Value::to_display_string()`/`to_string_repr()`
  themselves are unchanged (no interpreter context to read the mode from) —
  the fix is at every place that had that context and wasn't using it.
- Regression: `test_i18n_mode_affects_interpolation`,
  `test_i18n_mode_affects_juxtaposition`, `test_i18n_mode_affects_concat_build`
  and their `_vm` parity counterparts in `zymbol-interpreter/tests/e2e.rs`.

**Numeral mode, audited: collections, the round trip, and the cost of the fix**

An audit of the change above found three things it left undone. A fourth
finding — that the mode also reaches text the program uses as *data* (file
names, shell commands built by interpolation) — is **intended behaviour**, not a
defect: `#d0d9#` states how this program writes numbers, and validating that is
the developer's responsibility. It is now documented as such in GUIDE.md
("Intent and Responsibility"), alongside the one exception: `json::encode` keeps
emitting ASCII, because a serialization format has a grammar of its own.

- **Collections still reverted to ASCII.** `>> [1, 2, 3] ¶` printed
  `[1, 2, 3]` under an active mode while each element printed on its own came
  out in the active script — the conversion applied the mode at the top level
  only, so a number stopped following it by the mere fact of sitting in a list.
  Fixed with `Value::to_display_string_in`/`to_repr_string_in` (tree-walker) and
  `Value::to_display_in` (VM), recursive over arrays, tuples and named tuples,
  used by `format_value`, `numeral_repr` and both `Print` branches. Brackets,
  commas and separators stay ASCII.
- **The digits did not come back.** `#|…|` normalized Unicode digits, but
  `#.N|…|`, `#!N|…|`, `<<###`, `<<#.` and `<<#(n,d)` did not — a program could
  render `१२०` and then refuse to read it, and a user could not type what the
  program had just shown them. All numeric casts now normalize through
  `ascii_digits` (a shared helper in each engine) before parsing. Non-numeric
  strings are still rejected.
- **The VM answered 0 where the tree-walker raised.** `#.1|"४२"|` was a runtime
  error in the tree-walker and `0` in the VM; `c|…|`/`e|…|` on a non-number was
  an error in one engine and `0.0` in the other. Both now fail, with the
  tree-walker's message. (Found by the audit, present since before the numeral
  work.)
- **Performance regression from the original fix, removed.** Routing every
  concatenation through `numeral_int` allocated an intermediate `String` even in
  ASCII mode, costing ~8% on `"label" i` in a loop (3M iterations: VM 0.34 s →
  0.37 s, tree-walker 0.750 s → 0.793 s). `map_ascii_digits` now takes its
  buffer by value and the VM's hot concatenation paths write straight into the
  destination when the mode is ASCII: back to 0.32–0.34 s / 0.75 s.
- Also routed: the VM's `ReadLine` prompt, the last `print!` of a value that
  still used `Display`.
- Regression: `test_i18n_mode_reaches_array_elements`,
  `…_tuple_elements`, `…_interpolated_array`, `…_array_elements_vm`,
  `test_round_accepts_unicode_digits`, `test_trunc_accepts_unicode_digits`,
  `test_round_accepts_unicode_digits_vm` and
  `test_round_rejects_non_numeric_string_in_both_engines`; the web example
  `examples/numerals/composed.zy` covers collections and the round trip in the
  CLI↔JS parity run.

**Ordering comparisons: one rule, and no second-class digit script**

`? "5" > 5` coerced the string and answered `#0`; `? "४२" > 5` raised *cannot
compare string '४२' with integer 5*. Same operator, same shape of operands, and
the only difference was which script wrote the digits — either both are strings
or both are numbers, anything else makes every script but ASCII a second-class
citizen of its own language.

- The rule, now the same in the tree-walker, the VM and the JS engine:
  **numeric** when both sides are numbers, where a string counts as a number if
  `#|…|` would convert it (digits from any of the 69 scripts);
  **lexicographic** when both sides are non-numeric text; **an error** when a
  number meets text that is not a number. Equality is deliberately excluded —
  `==` still never coerces, so `"5" == 5` and `"५" == 5` are both `#0`.
- The three engines had three implementations of ordering and disagreed *even in
  ASCII*: `"5" > 5` was `#0` in the tree-walker and `#1` in the VM (whose
  `cmp_direct` returned "greater" for every pair outside its table); `"10" > "9"`
  was `#1` in the tree-walker and `#0` in the VM; and the VM's call-frame loop
  had a third variant that answered `false` for everything but `Int`/`Int`.
  `"४२" > "९"` was `#0` in both engines where `"10" > "9"` was `#1`.
- Replaced by `cmp_order`/`cmp_order_error` (VM, used by both interpreter loops)
  and the rewritten string arms of `compare_values` (tree-walker), with
  `orderValues` mirroring them in `web/src/zymbol/zymbol.js`. Comparison errors
  now carry the same text in every engine (the JS engine also stops calling the
  operators `Lte`/`Gte`).
- Also aligned: `'a' < 'b'` and `#0 < #1` were a VM feature and a tree-walker
  error; both engines compare them now.
- Regression: `test_order_numeric_string_any_script`,
  `test_order_non_numeric_strings_stay_lexicographic`,
  `test_order_number_against_text_is_an_error` and
  `test_order_rule_is_identical_in_both_engines`.

**Static-tooling audit: what `check` and the LSP could not see**

Running the analyzer over the workspace's ~918 `.zy` files and diffing its
diagnostics against `zymbol check` and against what actually happens at run time
surfaced four divergences. The recursive `check` is filed under **Changed**
above (it is new coverage, not a repaired behavior); the other three are bugs.
The audit is repeatable: `crates/zymbol-analyzer/examples/lsp_scan.rs` prints
the analyzer's diagnostics for a list of files.

- **A re-export was dropped on the indexer's first pass.**
  `index_background_module` registered a file's imports *after* reading its
  export block — but a re-export (`alias::item => name`) resolves its source
  through that same file's alias map, which did not exist yet. Every i18n layer
  module therefore looked like it exported nothing: **33 false
  `export-not-found` diagnostics** across serpiente, klingon_galaxy,
  aprende_zymbol and api_demo, on code that runs correctly. Imports are now
  registered first. Count after the fix: 0.
- **`std/` modules were a blind spot for every static tool.** They have no file
  on disk, so an alias bound to one was never validated: `math::inventada()`,
  `m::PI()` (calling a constant), `m.sin` (reading a function as a value), and a
  typo in a stdlib re-export (`t::widht => ancho`, which silently breaks every
  caller of an i18n layer) all passed `zymbol check` in silence and showed
  nothing in the editor. `zymbol_common::stdlib` is now the shared export table
  — names plus arity — and both `check` and the LSP report through the single
  `zymbol_semantic::check_stdlib_access`, with a "did you mean" for near
  misses. A named-tuple field may legitimately share an alias's name
  (`resp.json.user`), so only a name that does not itself follow `.` or `::` is
  read as a module access.
  `crates/zymbol-cli/tests/stdlib_parity.rs` fails if the table ever drifts from
  what the tree-walker and the VM compiler actually implement, so the fix cannot
  rot the way a hand-maintained list would. See REFERENCE.md L27.
- **The formatter could not format a file with an escaped literal in a match
  pattern.** `format_pattern`'s `Pattern::Literal` arm wrote `lit.to_string()`
  — `Display`, which does not escape — while the *expression* path correctly
  used `escape_char`/`escape_string`. So `'\n'` in an expression formatted fine
  and `'\n'` in a `??` arm came back as a real newline between two quotes, which
  no longer lexes. The fail-closed safety gate caught it every time and refused
  to write (no file was ever corrupted), but that made `zymbol fmt` unusable on
  any file with `'\n'`, `'\t'`, `'\r'`, `'\0'` or `'\\'` in a match arm — which
  is exactly what key handling in a TUI program looks like. String patterns took
  the same path. Both now route through the expression escaper.
- Regression: `crates/zymbol-semantic/src/stdlib_access.rs` (8 cases),
  `crates/zymbol-cli/tests/cli_check_stdlib.rs` (4 cases),
  `crates/zymbol-cli/tests/stdlib_parity.rs`, and
  `tests/bugs/bug_char_escape_lexing.zy`, which is in the formatter property
  corpus — `fmt_property.sh` reported it as a P1 failure before the fix and
  reports 0 failures after.

**Findings from the zy-GO validation project (HLZ-001 … HLZ-009)**

Building [zy-GO](https://github.com/zymbol-lang/zy-GO) — a Go/囲碁 game whose
engine is 13 modules across four subdirectories — surfaced nine divergences.
Six were bugs, two were diagnostics that named neither cause nor fix, and one
was a documentation table that sent readers to write a TUI that could not
respond to the cursor keys.

**HLZ-001 — a module constant could not carry a sign**
- `NAME := -1` inside a module body was rejected as E013 "initializer must be a
  literal": a signed number parses as unary minus applied to a literal, which is
  an expression node, but `-1` is a constant, not a computation.
- Both the parser gate and the semantic defence-in-depth gate now accept a
  signed literal, and they share the same rule so they cannot drift apart.
- Regression: `tests/modules_scope/out_param_module.zy`, plus unit tests in
  `zymbol-semantic` for the accepted and still-rejected forms.

**HLZ-002 — an index computed from parameters was rejected as Float**
- `arr[(r - 1) * n + c]` inside a function failed analysis with "array index
  must be Int, got Float", though every operand is an integer at runtime.
- Cause: a parameter used in arithmetic was constrained to `Numeric`, and
  `Numeric` resolved to `Float` — asserting more than was known.
- New `ZymbolType::Number` means "Int or Float, undetermined": accepted as an
  array index, compatible with Int and Float and with nothing else. The static
  error for passing a String to a function that adds to its parameter is
  preserved, and now reads "expects Number" rather than the inaccurate
  "expects Float".
- Regression: `tests/modules_scope/subfolder_dot_convention.zy`.

**HLZ-003 — `==` was the only comparison that did not promote Int and Float**
- `##.0 == 0` was `#0` while `##.0 >= 0` and `##.0 <= 0` were both `#1`. Since
  the two values print identically, the contradiction was invisible: a failing
  assertion read "expected 0, got 0".
- `values_equal` in the tree-walker now promotes, as `compare_values` already
  did. The VM's `cmp_direct` already promoted, so `==` was also a silent engine
  divergence; `Value::equals` and the `CmpEqImm`/`CmpNeImm` fast and slow paths
  are aligned too — a Float subject in `?? 3.0 { 3 => … }` used to raise a type
  error in one and leave the destination register unwritten in the other.
- Regression: `tests/arithmetic/int_float_equality.zy` (TW == VM), plus unit
  tests in `zymbol-interpreter`.

**HLZ-004 — the documented dot convention was rejected by `check` and the LSP**
- `# .folder_file` in `folder/file.zy` is the convention in
  `tests/i18n/DOT_CONVENTION.md`. Validation stripped the leading dot and then
  compared the whole remaining name against the file stem, so `.core_board` was
  measured against `board` and every subdirectory module failed E001.
- The dotted form now compares against `<parent>_<stem>`. `zymbol run` had
  always accepted these modules; `check` and the LSP rejected them, which made
  `zymbol check` unusable on any project organised in folders — 11 of zy-GO's
  13 modules.
- Regression: `tests/modules_scope/subfolder_dot_convention.zy` and four unit
  tests, including a multi-byte folder name.

**HLZ-005 — `./../x` failed with a diagnostic that explained nothing**
- The old message was "expected module path" followed by "unexpected token:
  Slash". The spelling stays rejected on purpose: the AST records only
  `parent_levels`, so `./../x` and `../x` are indistinguishable once parsed and
  the formatter's token-stream safety gate would refuse any file using it. What
  was wrong was the diagnostic, which now names the fix.
- Regression: `tests/errors/parser/parent_path_alias.zy`.

**HLZ-006 — GUIDE.md documented the wrong arrow keys**
- §3b said `<<|` returns `'U'`, `'D'`, `'L'`, `'R'`. It returns the arrow
  glyphs `'↑'`, `'↓'`, `'←'`, `'→'`. Following the guide produced a TUI that
  drew correctly and ignored the cursor keys, with no error to read, because
  the key fell through to the default match arm. `serpiente/logica.zy` has
  matched on the glyphs since v0.0.5.
- Corrected, with a note that this leaves every ASCII letter free for commands.

**HLZ-008 — the VM silently dropped output parameters of module functions**
- `alias::f(x<~)` compiled without a `SetupOutputWriteback`: the caller's
  variable was never updated. No error, no warning, just the original value.
- `compile_import` reserved chunk slots for module functions but never
  registered their output-param flags, which only happened for the main
  program's own functions.
- Consequence downstream was an out-of-bounds crash far from the cause, because
  a board passed as `局面<~` silently never changed. It is why zy-GO shipped
  tree-walker only.
- Regression: `tests/modules_scope/out_param_module.zy` (TW == VM).

**HLZ-010 — the VM turned an interpolated constant into literal text**

- `"{DIR}/f.txt"` inside a function body compiled to the eight characters
  `{DIR}/f.txt` under `--vm`. `compile_interpolated_string` looked the name up
  in the local registers and, on failure, fell straight through to its
  literal-text branch — never consulting `global_consts`, where every top-level
  constant lives, nor `global_var_map`.
- Silent, and scoped in a way that hid it: the same string at the top level
  worked, and a direct `>> K` inside the same function worked. Only
  interpolation, only inside a function, only under the VM.
- Found by a benchmark harness that played sixty-four games and wrote zero
  records, because its output path was built this way. `io::write` was handed
  `{記録場所}/9路_0001.kifu`, failed softly, and said nothing.
- Regression: `tests/modules_scope/interp_global_const.zy`, covering all five
  constant types, module-level mutable state, and the genuinely-unknown name
  that must stay literal in both engines.

**HLZ-009 — the VM could not slice a String inside a module function**
- `s$[3..]` raised "expected Array, Tuple, or NamedTuple, got String". The
  `ArraySlice` instruction handled the three collection types but not String,
  and it was only reached when the subject was a runtime value rather than a
  literal the compiler could fold — so the gap appeared inside module functions
  and nowhere else.
- Regression: `tests/modules_scope/out_param_module.zy`.

With HLZ-008 and HLZ-009 fixed, all six zy-GO test suites pass under `--vm` as
well as the tree-walker.

**HLZ-007 — juxtaposition stopped at the first delimiter**

- Implicit concatenation only existed at statement level. `f(a " " b)`,
  `[a " " b]` and `(a " " b)` were all parse errors, so any composed string
  handed to a function needed an intermediate variable first.
- The finding was originally filed against string interpolation (`"{t.field}"`
  is rejected), but measuring zy-GO's side panel showed the interpolation limit
  was not what cost anything: nearly every intermediate variable there holds a
  *call*, not a field access, and no interpolation syntax would remove them.
  Two walls stood next to each other — interpolation admits only identifiers,
  and juxtaposition did not reach inside an argument list — and only the second
  one was load-bearing.
- Juxtaposition now works in call arguments, array elements, tuple elements and
  grouped expressions, with the same same-line rule as at statement level. A
  comma still separates arguments; a following `(` never continues the chain in
  these positions, because there it is ambiguous with a lambda, a tuple and a
  grouped expression.
- Parser-only change: the AST node (`BinaryOp::Concat`) already existed, so the
  tree-walker, the compiler, the VM and the formatter needed no changes.
- Cost of the trade: `f(a b)` with a forgotten comma now concatenates instead of
  raising a parse error.
- Regression: `tests/strings/30_juxtaposition_delimited.zy` (TW == VM),
  covering arguments, nesting, commas, arrays, tuples, groups, `$*` composition
  and a lambda argument that must stay a lambda.

**HLZ-011 — a variable used only as a range bound was reported as unused**

- `total = xs$#` followed by `@ i:1..total { }` warned "unused variable
  'total'" even though the loop reads it. `analyze_expr`'s `Expr::Range` arm was
  a no-op, with a comment claiming the bounds were "literals/identifiers only" —
  but `start`, `end` and `step` are full `Box<Expr>`, so any variable used only
  as a bound never counted as a use.
- The warning surfaced non-deterministically (it depended on how many other
  variables shared the scope), which is why it hid: zy-GO's `設定描画` tripped it
  while the structurally identical `助言描画` did not.
- The arm now visits `start`, `end` and `step`. A genuinely unused variable
  still warns.
- Regression: `crates/zymbol-semantic/tests/underscore_semantics.rs`
  (`test_variable_used_only_as_range_bound`,
  `test_variable_used_as_range_start_and_step`,
  `test_genuinely_unused_still_warns`).

**MM-1 — `x°`/`°x` inside a function called from a `@` loop panicked the tree-walker**
- `loop_scope_depths` (the anchor indices for hot definitions) is now saved and
  restored across call boundaries in `SavedCallState`. Inside a function with no
  loops of its own, hot definitions anchor to the function scope, as documented.
- Regression test: `tests/bugs/bug_mm1_hot_def_fn_scope.zy` (TW == VM).

**MM-2 — module-state mutations made by intra-module calls were lost (TW)**
- Write-back now runs for every module frame (both `alias::` calls and bare-name
  intra-module calls) and is **diff-based**: only keys whose value changed
  relative to the injected snapshot are persisted, so an outer frame can no
  longer clobber a nested call's write-back with its stale copy.
- Same-module nested calls inject the caller's live values (not the stale store)
  and refresh the caller's copies on return, so sequential reads/writes across
  intra-module call chains are consistent.
- Parameters named like module variables shadow them and are excluded from
  write-back.
- Regression test: `tests/bugs/bug_mm2_module_state_helper.zy` (TW == VM).

**MM-3 — `\ x` inside a function poisoned the caller's same-named variable (TW)**
- `dead_variables` is now frame-local (saved/restored in `SavedCallState`);
  destroying a name inside a callee no longer raises a false
  `use after destruction` on the caller's variable.
- Regression test: `tests/bugs/bug_mm3_destroy_frame_local.zy` (TW == VM).

**MM-4 — modules loaded at runtime skipped semantic analysis**
- `zymbol run` now applies the same semantic gate as the entry file when
  importing a module — in **both** engines (tree-walker `load_module` and VM
  `compile_import`). A module whose function reassigns a `:=` constant fails at
  import time with a semantic error instead of executing with split-brain state.
- Defense in depth: module constants are re-marked `const` inside module
  function frames, so reassignment is a runtime error even if static analysis
  is bypassed.
- Regression test: `tests/bugs/bug_mm4_module_const_guard.zy` (TW == VM,
  identical error text).

**MM-10 / L23 — VM: each import alias got its own module state copy**
- The VM compiler recompiled a module on every import, allocating fresh
  global-variable slots per alias — two aliases to the same file (or a diamond
  dependency) held divergent state. Compiled modules are now cached by
  canonical file path: any later import binds its alias to the same chunks and
  global slots, matching the tree-walker's per-path state identity.
- Regression test: `tests/bugs/bug_mm10_alias_shared_state.zy` (two aliases +
  diamond, TW == VM).

**MM-11 / L24 — VM: leftover loop-iterator value diverged from the tree-walker**
- VM range loops used the named iterator's register as the loop counter, so
  after the loop it held the first out-of-range value (TW: last executed
  value), and body writes to the iterator could alter the iteration. The VM
  now advances a hidden counter and publishes it to the named variable at the
  top of each iteration — leftover and body-write semantics match the
  tree-walker in all range variants (step, reverse, break).
- Regression test: `tests/bugs/bug_mm11_iterator_leftover.zy` (TW == VM).

**MM-9 — root-scope constants vanished at call depth ≥ 2 (TW)**
- Constants declared with `:=` at the top level of a script are now recorded in
  a global constant table that is not swapped by call frames: they resolve at
  any call depth, through recursion and lambda frames, and stay immutable
  everywhere (`is_const` consults the table). Module frames do not see script
  constants (module isolation preserved). Constants declared inside blocks or
  function bodies remain lexically scoped; block-local constants are still
  forwarded (and now re-marked) one frame at a time.
- A parameter may shadow a forwarded constant — it stays assignable.
- Regression test: `tests/bugs/bug_mm9_const_call_depth.zy` (TW == VM).

- **Legacy export separators now name themselves.** `<=` or `:` inside a `#> {}`
  block reported `expected identifier in export item`, pointing at the separator
  while asking for an identifier the author had already written. Both now produce
  `legacy export rename separator` with a help line giving the `=>` form; the
  generic case gained a help line too (`crates/zymbol-parser/src/modules.rs`).

### Documented

- **MM-5**: constants pierce function isolation by design (GUIDE §9 note).
- **MM-6**: the `@ var:` iterator reuses a pre-existing outer variable of the
  same name; the leftover value is the last executed iteration value in both
  engines (GUIDE §8 note).
- **MM-7**: `x°`/`°x` run in both engines — the stale "tree-walker only /
  `@vm-skip`" note was removed from the GUIDE.
- **MM-8**: module state identity is per file path — several aliases to the
  same module share one state in both engines (GUIDE §17 note).

**I18N.md rewritten.** The previous document was written against the pre-0.0.6
`<=` alias syntax and none of its 35 examples parsed: the breaking change that
introduced `=>` ([0.0.6], `feat(syntax)!`) updated the other reference documents
but touched only one line of this one. It is preserved as
[I18N_DEPRECATED.md](I18N_DEPRECATED.md) with a banner naming the cause; the new
`zymbol-design/I18N.md` covers both internationalization mechanisms — re-export layers
for code (now including how to wrap `std/*` modules) and dispatcher modules for
runtime text, which the old document never documented at all. Every code block in
it is extracted to a clean tree and executed in both engines before publication.

- **Keys belong in the base language.** The runtime-text section documents the
  convention validated in zy-GO: i18n keys are concepts in the language the
  program is written in, each carrying a domain prefix (`区画.アゲハマ`, never
  plain `アゲハマ`). The prefix is what stops a key from ever equalling its own
  translation, which is what keeps completeness decidable in the base language.
- **GUIDE §Re-export**: the prose still said the rename separator was `:`, and a
  note still warned about L3 (`alias.CONST`) after it had been fixed.
- `tests/i18n/matematicas/` — the four module files declared `# .ελληνικά`
  instead of `# .matematicas_ελληνικά`, so they failed `zymbol check` with E001
  even though `zymbol run` executed them (the check does not reach modules
  arrived at through an import).
- The Mandarin translation layer both I18N documents describe never existed:
  `matematicas/中文.zy` and `中文_应用.zy` are now present with their golden
  file, so the suite covers the four languages the pattern claims.
- `tests/i18n/test_all_i18n.sh` invoked `app_coreano.zy`, `app_griego.zy` and
  `app_hebreo.zy`, none of which exist under those names — the script had been
  dead since the consumers were renamed. Rewritten around what
  `expected_compare.sh` does *not* do: it runs `zymbol check` on every layer
  (the gap that let E001 hide) and diffs the tree-walker against `--vm` for
  every consumer.

---

## [0.0.7] — 2026-07-02

### Added

**Native stdlib expansion — `std/json`, `std/io`, `std/net`**
- `std/json`: `decode(text)` / `encode(value)` — JSON object ↔ `NamedTuple`
  (key order preserved), array ↔ `Array`, `null` ↔ `Unit`. Soft `##Parse(...)`
  on malformed data.
- `std/json::decode_map(text, map)` — decodes **and** recursively renames
  object keys per a `NamedTuple` map (field name = source key, String value =
  new name), enabling **data-level i18n**: JSON keys from external APIs can be
  read in the consumer's language. Keys absent from the map are kept verbatim;
  an empty `()` map behaves like `decode`. Full VM parity (builtin id 202).
  Test: `tests/stdlib/stdlib_json_decode_map.zy`.
- `std/io`: `read`, `write`, `append`, `exists`, `delete`, `list`, `mkdir` —
  soft `##IO(...)` on filesystem failure.
- `std/net`: `get`, `post`, `post_json`, `head` (blocking HTTP, rustls TLS) —
  soft `##Network(...)` on failure. `get`/`post`/`post_json` accept an optional
  trailing `headers` argument: an array of `(name, value)` tuples.
- All modules ship with full VM parity and Spanish i18n adapters; wrong
  argument types are hard errors (see the REFERENCE.md error taxonomy).
- Example projects under `examples/`: `api_demo/` (public REST APIs) and
  `zethy_cli/` (AI assistant over `std/net` + `std/json` + `std/io`).

**Static undefined-function detection at `check` time**
- A bare-identifier call that is neither a known function, a variable, nor a
  module alias is now a semantic error instead of failing at runtime.

**`std/db` — vendor-neutral database access via ODBC**
- `connect/disconnect`, `exec`, `query/query_one/query_value`, `tx`,
  `begin/commit/rollback`, savepoints, `exec_script`, `table_exists`;
  Spanish i18n adapter (`db_es`). Full VM parity (builtin ids 500–514).
- Zymbol bundles no engine: the OS supplies the per-engine ODBC driver
  (validated live against SQLite and PostgreSQL with the same program).
- Availability: included in Windows prebuilt binaries (ODBC ships with the
  OS) and in source builds (default `db` cargo feature). The prebuilt
  Linux/macOS binaries are compiled without it — the ODBC driver manager
  needs `dlopen`, impossible in a fully static binary (REFERENCE.md L17).

**Formatter property harness** (`tests/scripts/fmt_property.sh`)
- Verifies P1 reparse, P2 idempotence, P3 runtime-output equality and
  P4 comment preservation over every `.zy` in `tests/` + `examples/`;
  `--baseline` mode gates CI on regressions.

**Typed/validated input via cast typespecs** (`<< ##.(5,2) "prompt" var`)
- Re-prompts until input matches the typespec (TW + VM parity).

**Deep functional update in the VM** (`arr[i>j>…]$~ val`)
- New `DeepSet` bytecode instruction: walks an index path (Int steps; String for
  a named-tuple field) and returns a new collection with the addressed element
  replaced. Previously a VM compile error ("collection update on non-index expr").
- All `$~` forms now route through `DeepSet`, which also fixes positional-tuple
  update in the VM (`t[2]$~ 999` failed with "expected Array, got Tuple" while
  the mutating `t[i] = val` correctly keeps rejecting tuples).
- New parity test: `tests/collections/deep_update.zy` (2/3-level paths, negative
  and computed indices, tuples, named-tuple nesting, `$~` inside a HOF lambda).

### Changed

**Nested `Unit` now displays as `()` in the tree-walker (engine display unification)**
- A `Unit` inside an array, tuple, or named tuple rendered as an empty hole in
  the tree-walker (`[1, , 3]`) but as `()` in the VM. Both engines now print
  `[1, (), 3]` — the last known display divergence between engines. Standalone
  `Unit` still prints nothing (both engines, unchanged). Affects e.g.
  `json::decode` of JSON `null` inside arrays/objects.
  Parity test: `tests/collections/unit_display_nested.zy`.

**Dismissed (validated with the language author, 2026-06-12)**
- `do-while ~>` (NI01) and match identifier binding (NI03) will NOT be
  implemented: their workarounds are the idiomatic forms, and coining new
  syntax for them violates the symbolic-minimalism rule. Marked as dismissed
  in ROADMAP.md, REFERENCE.md (L12), IMPLEMENTATION.md, and the EBNF.

**Formatter redesign — fail-closed and faithful**
- A safety gate (token equivalence, reparse, statement shape, comment
  count) refuses to emit non-equivalent output: `zymbol fmt` can no
  longer corrupt a file.
- The parser now preserves user parentheses (`Expr::Group`), assignment
  sugar (`+=`, `++`, `--`, indexed forms), `¶` vs `\\`, input typespecs,
  export-block commas and bracket forms, so the formatter reprints
  exactly what was written.
- Comments are re-emitted by source position (span interleaving); the
  old line-matching merge pass — the source of code-duplication bugs —
  was removed entirely.
- `FORMATTER_RULES.md` rewritten to match the enforced contract.

### Fixed

- `zymbol fmt` corrupted hot-def assignments (`total° += 10` became
  `total = total + 10`), dropped typed-input casts, stripped user
  parentheses (often breaking the program), moved the mutable-param
  marker (`num~` → `~num`) and could duplicate code while re-merging
  comments. All of these now format faithfully or fail closed.
- **L16 — `!?` corrupted the caller's scope when a called function failed.**
  Tree-walker: every error exit of a function/lambda call now restores the
  caller's state (`restore_call_state`) before propagating — previously the
  early `?` return left the function's isolated scope in place, making every
  outer variable undefined after the catch. VM: `raise!` now unwinds the
  frame stack to the nearest ancestor frame with an active catch (popping
  callee frames and registers) instead of only checking the top frame, so
  `:!` fires for errors raised at any call depth. Regression test:
  `tests/bugs/bug_l16_try_scope_restore.zy` (TW == VM).
- **L14 — destructuring silently overwrote `:=` constants.** Now a semantic
  error at `check` time ("cannot reassign constant"), consistent with direct
  reassignment. Test: `tests/errors/semantic/const_destructure_overwrite.zy`.
- Postfix operators in `>>` juxtaposition (former L1) covered by a new
  regression test: `tests/bugs/regression_postfix_output.zy`.
- **L9 and L13 verified already fixed; docs were stale.** L9: no more
  false-positive "unused variable" warnings for variables used only in string
  interpolation or BashExec (test: `tests/errors/semantic/no_false_positive_unused.zy`).
  L13: `$!!` inside lambdas propagates the error as an early return to the
  lambda's caller — identical to named functions, both engines (test:
  `tests/lambdas/error_propagate_lambda.zy`).
- **`zymbol check` printed every module error twice.** `ModuleAnalyzer::analyze`
  returned its findings in the `Err` AND retained them in `diagnostics()`; both
  channels were printed. `analyze` now drains its findings into the `Err`, so
  `diagnostics()` only carries `validate_exports` results. E00x semantic
  goldens regenerated (single occurrence per finding).
- **LSP diagnostic parity with `zymbol check`** (audit over the full 521-file
  corpus). The LSP pipeline now runs module analysis — E001 (name mismatch),
  E002 (module not found), E009 (duplicate export) and export validation were
  invisible in the editor. Ambiguous-lifetime severity raised from HINT to
  WARNING to match `zymbol check`. Remaining intentional difference: on files
  with parse errors the editor analyzes the recovered AST while `check` stops.
  New audit tool: `cargo run -p zymbol-analyzer --example dump_diagnostics`.
  Tests: `test_module_errors_in_pipeline`, `test_ambiguous_lifetime_is_warning`.
- Workspace metadata: real repository URL, ghost crate entries removed.
- Security: `bytes` 1.11.0 → 1.11.1 (RUSTSEC-2026-0007).

---

## [0.0.6] — 2026-06-07

### Changed (Breaking)

**`FatArrow` operator `=>` for match arms, import aliases, and export renames**
- Match arm separator: `pattern => result` (was `pattern : result`).
- Import alias separator: `<# path => alias` (was `<# path <= alias`).
- Export rename separator: `#> { fn => pub }` (was `fn <= pub_name`).
- Rationale: `=>` reads as "maps to" / "becomes" — unambiguous across all contexts.
- Full design history: `IMPL_V005.md §Feature-7`.

### Improved

**Standalone binaries now embed bytecode instead of source (~60% smaller)**
- `zymbol build` previously embedded the raw `.zy` source and re-ran the full
  pipeline (lex → parse → compile) on every execution, shipping lexer, parser,
  AST, compiler, and interpreter as dead weight in the standalone binary.
- New approach: compile to bytecode **at build time** inside `zymbol build`,
  serialize via `bincode`, and embed the bytes. The generated binary links only
  `zymbol-bytecode` + `zymbol-vm` (2 crates instead of 7).
- `zymbol-bytecode`: all types (`CompiledProgram`, `Instruction`, `Chunk`,
  `GlobalInit`, `BuildPart`, `HotNeutral`) now derive `Serialize`/`Deserialize`.
- `zymbol-standalone`: `write_source()` replaced by `write_bytecode()`;
  `new_from_source` accepts `base_dir` for module resolution via
  `Compiler::compile_with_dir`.
- Template `main.rs`: 16 lines — `bincode::deserialize(BYTECODE)` + `vm.run()`.
- **Result: serpiente standalone 2.2 MB → 901 KB (~2.4× smaller). VM execution
  replaces tree-walker, startup has zero lex/parse/compile overhead.**
- This is also the foundation for the upcoming `.zyb` bytecode file format
  (see ROADMAP — "Bytecode File Format").
- Reported by **[@wux4an](https://github.com/wux4an)** in
  [interpreter#1](https://github.com/zymbol-lang/interpreter/issues/1) —
  whose honest critique of the `zymbol build` limitations on release binaries
  directly motivated this redesign.

### Added

**Typed wildcards in test golden files (`***time***`, `***float***`, etc.)**
- `.expected` files now support typed regex wildcards alongside the existing `****` glob:
  - `***int***` — any integer (`-?[0-9]+`)
  - `***float***` — any float, including scientific notation
  - `***num***` — any number (int or float)
  - `***time***` — execution timing values such as `0.167s` or `12ms`
  - `***date***` — ISO 8601 dates such as `2026-05-26`
  - `***path***` — any non-whitespace path
- Matching uses `re.fullmatch` via Python 3 (always available); falls back to
  the existing `****` glob when Python 3 is absent.
- New `--regen --smart` flag in `expected_compare.sh`: automatically detects
  timing and date patterns in the output and replaces them with the corresponding
  wildcard. Fixes `stress_v2/bench_*.zy` tests that failed due to timing variance.
- Same typed wildcards available in `semantic_compare.sh`.
- `vm_compare.sh`: restored `tests/manual/` files (466 total; 463 PASS + 3 `@vm-skip`).

**REPL test harness — headless integration and CLI tests (`zymbol-repl`)**
- New `tests/common/mod.rs` — `ReplTestHarness`: wraps `Interpreter<Vec<u8>>` for TTY-free testing.
  Supports mocked `<<` input via `set_input_fn` + `Rc<RefCell<VecDeque<String>>>`.
  Methods: `run_line`, `output`, `value`, `error`, `history`, `variables`.
- `tests/repl_integration.rs` — 27 integration tests covering: pIqaD digit/letter/alphabet roundtrip,
  variable listing, history order and empty-line skipping, `<<` input (no-prompt, whitespace trim,
  empty string, numeric cast int/float, with prompt, sequential, usable in expression),
  `<<|?` non-blocking (headless → `'\0'`, no error), `<<|` blocking (headless → error),
  `>>|` TUI block (headless → raw-mode error), RESET scope, undefined-variable and syntax errors.
- `tests/cli_repl.rs` — 11 CLI subprocess tests using `assert_cmd`: basic output, arithmetic,
  pIqaD roundtrip, variable persistence, `>>~` ANSI escape sequences (single/multiple/multichar),
  `>>!` clear-screen ANSI codes, `>>?` terminal size and condition.
- `line_editor.rs` — 4 new unit tests: `cursor_word_left/right`, `delete_word_before/after`.

**REPL improvements (zymbol-repl)**
- `count_display_width`: `s.chars().count()` → `s.width()` (unicode-width crate).
  Fixes cursor misalignment with CJK (2-col), emoji (2-col), pIqaD PUA (1-col, unchanged).
- Word navigation: `Ctrl+Left/Right` (word jump), `Ctrl+W` (delete word before), `Alt+D` (delete word after).
- Persistent history: loaded from `~/.zymbol_history` on startup, saved on exit.
- Batch mode (`start_batch`): detects piped stdin via `IsTty`; runs without raw mode — enables
  `assert_cmd` CLI tests and `zymbol repl < file.zy` scripted usage.
- `RESET` command: clears all variables and function definitions from the interpreter scope.
- New dependencies: `unicode-width = "0.2"`, `dirs = "5"`.

**VM fix — `<<|` blocking key input propagates error in headless mode**
- `Instruction::ReadKey` (blocking): `Err(_) => break '\0'` replaced with
  `Err(e) => return Err(VmError::Generic(e.to_string()))`.
  Tree-walker and VM now produce identical output (`Runtime error: Failed to initialize input reader`)
  when `<<|` runs without a TTY, enabling automated TW/VM parity testing.

**`@vm-skip` removed from all three `tests/manual/tui/` files**
- `05_key_input.zy`: VM now errors identically to TW on headless `<<|`.
- `06_tui_block.zy`: TW and VM always produced identical headless error; tag was unnecessary.
- `07_output_pos_sparse.zy`: TW and VM always matched; tag was unnecessary.
- `vm_compare.sh` result: **478/478 PASS, 0 FAIL, 0 SKIP** (was 466 PASS + 3 `@vm-skip`).

**New E2E test category: `tests/input/`**
- 8 golden-file tests for the `<<` input statement, each with a `.input` companion file:
  `01_basic`, `02_numeric` (int), `03_multiple` (3 sequential), `04_trimming` (whitespace stripped),
  `05_prompt_displayed`, `06_in_condition` (drives branch), `07_in_loop` (accumulates sum), `08_numeric_float`.
- `.input` companion files: `expected_compare.sh` and `vm_compare.sh` now auto-detect a `.input`
  file alongside any `.zy` test and pipe it as stdin — no script arguments required.

**New TUI E2E tests in `tests/tui/`**
- 4 new golden files: `05_output_pos_multiple` (3 consecutive `>>~`), `06_clear_then_pos` (`>>!` + `>>~`),
  `07_terminal_size_ops` (`>>?` decomposed + arithmetic), `08_output_pos_multichar` (multi-char `>>~` text).

**GAP-Z009 regression test — named functions retain module aliases as HOF values**
- New test `tests/bugs/bug_named_fn_module_alias_hof.zy` covers the case where a named
  function referencing a module alias (e.g. `mat::sqrt`) is passed as a first-class value
  to a higher-order function and invoked from inside it. Previously failed with
  `"undefined module alias: 'mat'"`.

**`<<` input support in VM (IMPL-V005-INPUT)**
- `ReadLine(dst, Option<Reg>, bool)` — new bytecode instruction. Reads a line from stdin,
  optionally printing a prompt register first; `bool` flag enables numeric cast (Int/Float/String).
- Compiler: `Statement::Input` now compiles to bytecode. Simple prompts → `LoadStr`; interpolated
  prompts → `BuildStr` from `Vec<StringPart>`. `InputCast::Numeric` passes `true` to `ReadLine`.
- VM: handler mirrors interpreter behavior — inside TUI block (`tui_stack` non-empty) temporarily
  disables raw mode and shows cursor for input, then restores; numeric cast uses `normalize_unicode_digits`.
- Def-use analysis updated for `ReadLine`.

### Fixed

**BUG-007 — Semantic checker incorrectly rejected recursive integer functions after GAP-Z008**
- Functions like `gcd(a, b) { <~ gcd(b, a % b) }` were rejected with
  `"argument 2 has type Float, but function expects Int"` when the parameter `a`
  had only a `Numeric` constraint (no direct Int evidence). `Numeric.to_type()`
  returns `Float` (GAP-Z008), making `a % b` resolve to `Float`, which then
  failed against `b`'s `Exact(Int)` type in the recursive call.
- Root cause: `types_compatible_static()` in `zymbol-semantic/src/type_check.rs`
  had no `(Float, Int)` arm — fell through to `_ => false`.
- Fix: added `(ZymbolType::Float, ZymbolType::Int) => true` — bidirectional
  numeric compatibility, consistent with the runtime's dynamic dispatch (BUG-Z001).
- New test: `tests/bugs/bug_semantic_numeric_recursive.zy`.

**`<<` inside `>>|` TUI block freezes terminal**
- `execute_input` (interpreter) and VM `ReadLine`: when `tui_depth > 0` / `tui_stack` non-empty,
  now calls `disable_raw_mode()` + `cursor::Show` before reading and restores after.
  Previously `read_line()` blocked indefinitely because raw mode discards `\n`.

**`>>|` cursor not at (1,1) on entry**
- `execute_tui_block` and VM `EnterTui`: added `cursor::MoveTo(0, 0)` immediately after
  `EnterAlternateScreen`. Some terminals inherit the main-screen cursor position, causing the
  first `<<` prompt or `>>~` output to appear at arbitrary rows.

### Test suite — [0.0.6]

| Suite | Result |
|-------|--------|
| `cargo test` (all crates) | **820 / 820 pass** |
| `expected_compare.sh` (all) | **464 / 464 pass** |
| `expected_compare.sh tui` | **8 / 8 pass** (+4 new: multi-pos, clear+pos, size-ops, multichar) |
| `expected_compare.sh input` | **8 / 8 pass** (new category: `<<` with `.input` companion files) |
| `expected_compare.sh gaps` | **33 / 33 pass** |
| `expected_compare.sh bugs` | **19 / 19 pass** |
| `vm_compare.sh` | **478 / 478 PASS, 0 SKIP** (was 466 PASS + 3 `@vm-skip`) |
| `zymbol-repl` unit + integration + CLI | **48 / 48 pass** (10 unit · 27 integration · 11 CLI) |

---

## [0.0.5] — 2026-04-29

### Added

**Hot Definition operator `°` (U+00B0) — two-form scope anchoring**
- Two LHS forms with distinct scope lifetimes:
  - `x° op= n` (postfix) — anchors to the nearest enclosing `@` scope; variable dies when the loop ends.
  - `°x op= n` (prefix) — anchors to the scope **above** the nearest `@`; variable survives the loop.
  - Outside any loop both forms anchor to global/function scope (no difference).
- RHS hot read `p = p° + c` — returns neutral if undefined, does not anchor to any scope.
- Neutral values: `+=`/`-=` → `0`/`0.0`; `*=`/`/=` → `1`; array `$+` → `[]`; string juxtaposition → `""`.
- Warning emitted for semantically vacuous hot-def: `x° ^= 2` → always 0.
- Undefined variable error now includes hint: `'x' is undefined — did you mean 'x°' (hot definition)?`
- Implemented across: lexer (`HotIdent`, `PreHotIdent` tokens), parser (`hot`/`pre_hot` fields on `Assignment`),
  interpreter (loop scope stack with `push_loop_scope`/`set_at_nearest_loop`/`set_above_nearest_loop`),
  semantic type-checker with recursive pre_hot scan for nested `?`/`@` blocks.

**TUI / Terminal primitives (IMPL-V005)**
- `@~ N` — sleep N milliseconds. Implemented via `std::thread::sleep`; emits `Sleep` bytecode in VM.
- `>>!` — clear terminal screen (ANSI `\x1b[2J\x1b[H`). New `ClearScreen` instruction in VM.
- `>>?` — query terminal size; returns `(rows, cols)` positional tuple via crossterm. New `QueryTermSize` instruction.
- `>>~ (row, col, BKS, fg, bg) > items` — positioned output with optional style. Sparse syntax:
  any slot may be omitted (`>>~ (,,, 196) > "red"` sets fg only; `>>~ (3, 1) > "text"` positions only).
  BKS bitmask: `1`=Bold, `2`=Italic, `4`=Underline. ANSI 256-color palette (0=terminal default).
  Variable-based: `pos = (3, 1)` then `>>~ pos > "text"`.
- `<<| var` — blocking keypress read. Arrow keys → `'↑'`/`'↓'`/`'←'`/`'→'`; Enter → `'\n'`; Escape → `'\x1B'`.
- `<<|? var` — non-blocking keypress poll; returns `'\0'` if no key pending.
- `>>| { }` — TUI block: enters alternate screen + raw mode via crossterm; restores terminal on exit.
  New `EnterTui`/`ExitTui` instructions in VM with proper error propagation.
- Type-checker updated: `<<|` / `<<|?` now resolve without `undefined variable` error (GAP-S3 fix).
- New test directory `tests/manual/tui/` — manual cases covering all 6 TUI primitives.
- New VS Code snippets: `outp`, `outps`, `outpc`, `key`, `keynb`, `tui`, `sleep`, `cls`, `termsize`.

**String repeat operator `$*`**
- `"string" $* N` repeats a string N times. Implemented in tree-walker (`strings.rs`) and VM
  (`StrRepeat` instruction).
- New test: `tests/gaps/gap_serpiente_string_repeat.zy` (GAP-S1).
- VS Code grammar: `$*` added to `collection-operators` character class.
- New VS Code snippet: `repeat`.

### Fixed

**BUG-005 — VM tuple `==` and `<>` always returned `#0`**
- Tuple equality (`==`) and inequality (`<>`) in `--vm` mode always evaluated to `#0` regardless
  of actual content.
- Root cause: `cmp_direct()` and `Value::equals()` in `crates/zymbol-vm/src/lib.rs` had no `Tuple`
  arm — fell through to the `_ => 1` (not-equal) and `_ => false` defaults.
- Fix: recursive element-wise comparison added to both functions.
  `cmp_direct`: compares element by element, returns first non-zero or 0 if all equal.
  `Value::equals`: `a.len() == b.len() && zip.all(|(x, y)| x.equals(y))`.
- Additionally: `vm_extract_pos()` now unwraps a single-element outer tuple produced by the
  compiler when a variable-based `>>~ pos > ...` is used (was silently failing to move cursor).
- Root cause of Serpiente v0.0.5 bug: food detection `cab == (fr_com, fc_com + 1)` always false
  in VM mode → `comio` never set → score stayed 0 → second fruit never spawned.
- New test: `tests/bugs/bug_vm_tuple_equality.zy` (7 cases: literal, variable, arithmetic slot,
  `<>` inequality, Serpiente food-collision pattern, conditional, nested tuples).

**BUG-001 — Re-exported functions lose origin module scope**
- Functions accessed through an i18n re-export adapter (`alias::fn : newname`) raised
  `undefined variable` for any module-level variable the function read.
- Root cause: `eval_traditional_function_call` loaded context from the adapter module path,
  which carries no variables.
- Fix: `FunctionDef` now carries `origin_module_path: Option<PathBuf>`. The call site
  derives `effective_path` from that field, falling back to the caller's module only when
  the function has no recorded origin.
- New test: `tests/bugs/bug001_scope_reexport.zy` (3-file i18n fixture).

**BUG-002 — `><` CLI args capture not registered in semantic scope**
- `zymbol check` and the LSP reported `undefined variable` for any use of the captured
  identifier inside blocks (`? {}`, `@ {}`, etc.) after `>< args`.
- Root cause: `Statement::CliArgsCapture` had no handler in `type_check.rs`.
- Fix: added handler that calls `env.define_var(name, Array(String))`.
- New test: `tests/bugs/bug002_cli_args_scope.zy`.

**BUG-003 — LSP percent-decodes Unicode directory names in file URIs**
- VS Code sends `file:///home/user/%E6%BA%90%E7%A0%81/mod.zy` for paths inside directories
  with Unicode names (e.g. `源码/`). The LSP resolver built a path with the literal
  percent-encoded segment, which does not exist on the filesystem → `module-not-found` for
  every import inside those directories. CLI was unaffected.
- Fix: `uri_to_path` in `workspace.rs` now calls `percent_decode` before constructing the
  `PathBuf`. Multi-byte UTF-8 sequences (e.g. `源` = 3 bytes) are collected as raw bytes
  before UTF-8 reconstruction. No new dependencies.
- Four new unit tests in `workspace.rs`: encoded Unicode, plain Unicode, `%2F`, no-op.

**GAP-001 — Arithmetic expressions as slice bounds `$[start..end]`**
- `$[pos-1..end]` or `$[start..pos+1]` caused a parse error; only literals and plain
  identifiers were accepted as bounds.
- Root cause: `parse_collection_slice` called `parse_postfix` for bounds, which stops
  before `+`/`-` and cannot consume `..` without ambiguity.
- Fix: new `parse_slice_bound()` method in `collection_ops.rs` wraps `parse_postfix` with
  a `+`/`-` loop, stopping before `..`. Replaces all three bound call-sites in
  `parse_collection_slice`.
- New test: `tests/gaps/gap001_slice_arith_bounds.zy`.

**GAP-002 — Parenthesized expressions not accepted as `$++` items**
- `"prefix" $++ (expr)` failed with a parse error; `>>` accepted the same form correctly.
- Root cause: `parse_string_insert` gated item collection with `can_juxtapose()`, which
  intentionally excludes `LParen` to avoid lambda-comparator ambiguity in `$^+`.
- Fix: local `can_start` flag in `parse_string_insert` adds `TokenKind::LParen` without
  modifying `can_juxtapose` globally. `$^+` and juxtaposition chains are unaffected.
- New test: `tests/gaps/gap002_concat_paren_items.zy`.

**GAP-003 — `ambiguous lifetime` warning on every loop iterator variable**
- `@ elem:arr { }` always emitted `warning: ambiguous lifetime for 'elem'` regardless of
  whether the programmer had signalled intent.
- Fix in `def_use.rs` — two suppression rules, no new syntax:
  1. `_` prefix (`@ _elem:arr`): existing "intentionally ignored" convention now also
     suppresses the lifetime warning, consistent with unused-variable suppression.
  2. Pre-defined variable (`x = 0` then `@ x:arr`): if the variable already has a
     definition before the loop, the reuse is deliberate and no warning is emitted.
  Normal unnamed iterator variables still warn as before.
- New test: `tests/gaps/gap003_loop_iter_lifetime_warning.zy`.

**TUI-FIX-01 — `>>` inside `>>| {}` invisible before `<<|` key read**
- `execute_output()` writes to Rust's `Stdout` which is line-buffered; text without `\n`
  stays in the internal buffer until the next explicit flush.
  Inside a TUI block, the next flush was triggered by the following `>>~` call — always
  after the `<<|` read — so `>> "text"` before a key read was never visible to the user.
- Fix: added `tui_depth: u8` counter to `Interpreter`. `execute_tui_block()` increments it
  before executing the body and decrements it on exit. `execute_output()` calls
  `self.output.flush()` when `tui_depth > 0`.

**TUI-FIX-02 — `¶` / `\\` inside `>>| {}` broke column alignment**
- In raw mode, `\n` (LF) moves the cursor down but does NOT return to column 1.
  `execute_newline()` used `writeln!()` which emits only `\n`, causing subsequent text
  to appear offset from the left edge.
- Fix: `execute_newline()` emits `"\r\n"` (CRLF) when `tui_depth > 0`, `"\n"` otherwise.

**TUI-FIX-03 — TUI tokens not recognized as statement starters inside `>>`**
- Six v0.0.5 tokens (`KeyBlock`, `KeyNonBlock`, `OutputPos`, `OutputClear`, `OutputGate`,
  `AtTilde`) were absent from the statement-break list in `parse_output()`.
  When any of them appeared on the line after a `>>` statement, the parser attempted to
  consume them as output expressions and failed with `"expected expression, found KeyBlock"`.
- Fix: all six tokens added to the break-pattern in `crates/zymbol-parser/src/io.rs`.

### VS Code extension — v0.1.2

**Syntax highlighting:**
- `$*` added to `collection-operators` character class in `zymbol.tmGrammar.json`.
  `$*` was missing; strings and numbers using it were unhighlighted.

**Snippets (`zymbol.json`):**
- `outps` — `>>~ (row, col, BKS, fg, bg) > value` — positioned print with full style
- `outpc` — `>>~ (,,,fg) > value` — set foreground color without moving cursor
- `repeat` — `"str" $* n` — string repeat
- `hotacc` — `total° += value` — hot definition accumulator
- (Existing snippets `outp`, `key`, `keynb`, `tui`, `sleep`, `cls`, `termsize` shipped in this release.)

Built: `zymbol-lang-0.1.2-2026-05-04.vsix`

### Test suite — v0.0.5

| Suite | Result |
|-------|--------|
| `cargo test` (all crates) | all pass |
| `expected_compare.sh` (all) | **424 / 424 pass** |
| `expected_compare.sh gaps` | **20 / 20 pass** (+ gap001–003, gap-S1–S4) |
| `expected_compare.sh bugs` | **16 / 16 pass** (+ bug-S01, bug-S02, BUG-005) |
| `expected_compare.sh tui` | **5 / 5 pass** (2 vm-skip: `<<\|`, `>>|`) |

---

## [0.0.4] — 2026-04-16

### Breaking Changes

- **1-based indexing across all collections** — `arr[1]` is the first element.
  Index `0` now raises a runtime error instead of silently returning a value.
  Affects: arrays, tuples, named tuples, and strings.
  Negative indices are preserved: `arr[-1]` still means last element.

### Added

**Multi-dimensional indexing** (`arr[i>j>k]`)
- Scalar deep access: `arr[i>j>k]` — navigate nested arrays to a single value.
- Flat extraction: `arr[p ; q]` or `arr[[i>j]]` — returns a flat `Array`.
- Structured extraction: `arr[[g] ; [g]]` — returns an `Array` of `Arrays`.
- Range steps: `arr[i..j > k]` — range over one navigation dimension.
- Nested ranges: `arr[[i..j] ; [k..l]]` — double fan-out.
- New MANUAL.md section §11c. New test directory `tests/index_nav/` (15 cases).
- Deprecated: chained `arr[i][j]` syntax (still works, no longer recommended).

**Type conversion casts**
- `##.expr` — convert to `Float`.
- `###expr` — convert to `Int` (round).
- `##!expr` — convert to `Int` (truncate).
- New tokens: `HashHashDot`, `HashHashHash`, `HashHashBang`.
- New test directory `tests/casts/` (6 cases).

**String operations**
- `string$/ delim` — split string by delimiter, returns `Array(String)`.
- `base$++ a b c` — ConcatBuild: concatenate/append multiple items in one expression.

**Interpolated string literal**
- New `Literal::InterpolatedString` variant — strings with `{var}` are distinguished
  at compile time. Literal braces are escaped with `\{` and `\}`.

**Module system**
- Circular import detection: raises a clear `RuntimeError::CircularImport` instead
  of a stack overflow. The detection set propagates transitively to sub-modules.
- Private functions in modules can now call each other (intra-module calls, BUG-01 fix).
- Re-export from another module via `ExportItem::ReExport` (used by i18n nested modules).
- **Closed block syntax** (`# name { ... }`): module body is now explicitly delimited by
  braces. Flat/open syntax is no longer valid. Any token after the closing `}` is a parse
  error. `<#` imports, `#>` export block, literal constants, literal variables, and function
  definitions are the only elements permitted inside the block.
- **E013 — ExecutableStatementInModule**: new semantic error raised when an executable
  statement (`>>`, `<<`, function call, `?`, `@`, `!?`, `<~`, `<\ \>`, etc.) appears at
  module top-level. Variable and constant initializers must use a literal RHS; non-literal
  initializers also trigger E013.
- All existing module files migrated to block syntax (modules_scope, gaps, bugs, i18n).
- New tests `11_block_syntax_basic` and `12_private_state_block` covering block syntax
  end-to-end and private mutable state persistence inside blocks.
- MANUAL.md §17 rewritten: required block syntax, allowed/forbidden element table,
  E013 reference, all code examples updated.
- **E001 enforcement**: `# name { }` declaration must exactly match the filename stem.
  Dot-prefix convention (`# .name`) supported for subdirectory modules.
  E001 was previously defined but not triggered; it now fires on every `zymbol check`.
- **Module-file guard**: `zymbol run module.zy` detects a module declaration and exits
  with a clear error instead of silently doing nothing. Exit code 1.

**VM — full parity (320/320 tests)**
- Module private mutable state: new instructions `LoadGlobal(Reg, u16)` and
  `StoreGlobal(u16, Reg)`, `global_vars: Vec<Value>` field in the VM, `GlobalInit`
  in `CompiledProgram`.
- Float type propagation: Sub/Mul/Div/Pow now set `StaticType::Float` so downstream
  operations select the correct Float instruction variant.
- Lambda support in HOF: ~40 missing instruction arms added to `call_function`
  hot-loop; `$>` map / `$|` filter / `$<` reduce with lambdas now work in `--vm` mode.
- List pattern compilation: `??` match with `[a, b, *rest]` patterns now compiles
  to bytecode.
- Unicode numeric eval: `normalize_unicode_digits` converts any of the 69 supported
  Unicode digit scripts to ASCII before `#|expr|` evaluation.

**Test suite**
- `tests/errors/runtime/` — 10 regression cases: one per catchable/runtime error type
  (div-zero, index-zero, index-oob, type-cast, undefined-var, module-not-found, E004,
  E008, E010, E012). Verified with `expected_compare.sh errors/runtime`.
- `tests/errors/catchable/` — 5 catch-block cases: `##Div`, `##Index`, `##Type`,
  generic `:!`, and a combined all-types sequence. Verified with `expected_compare.sh errors/catchable`.
- `tests/errors/semantic/` — 18 semantic regression cases (E001–E013 + support modules).
  Verified with the new `tests/scripts/semantic_compare.sh` (uses `zymbol check`).
- `tests/scripts/semantic_compare.sh` — new script: runs `zymbol check`, strips ANSI
  codes, supports `****` wildcards and `--regen`. Mirrors `expected_compare.sh`.
- `tests/index_nav/` — 15 cases covering all navigation forms and error bounds.
- `tests/casts/` — 6 cases: to_float, to_int_round, to_int_trunc, expressions, errors.
- `tests/gaps/` — 8 cases: module const access, private state, export block position,
  BashExec edge cases.
- `tests/test_catch01–10` — 10 error-handling cases: basic, typed, finally, nested,
  loop, function, check, multiple, scope.
- `tests/scope01–05` — 5 scope cases: if block, nested blocks, loop block, match block,
  shadowing.
- 320 `.expected` files generated for the full VM parity suite.

**EBNF grammar** (`zymbol-lang.ebnf`, +226 lines)
- Formal rules: `nav_index`, `nav_path`, `nav_step`, `nav_atom`, `struct_group`.
- `numeric_cast_expr` rule for `##.`, `###`, `##!`.
- `index_suffix` updated: 1-based, negative indices supported.
- Comma-concat (`"a", b, "c"`) documented as removed; juxtaposition is canonical.

**Documentation** (MANUAL.md, +680 lines)
- New §11c Multi-dimensional Indexing.
- §4 Variables: subsections Variable Scope, Underscore Variables (`_name`),
  Explicit Lifetime End.
- §7 Match: List Patterns subsection.
- §11 Arrays: Negative Indices and Symmetric Slices subsection.
- §18 Data Operators: Type Conversion Casts subsection.
- §20 Known Limitations: L3 (module alias.CONST) and L4 (export block position)
  marked as Fixed.

### Changed

- All existing test cases in `tests/collections/`, `tests/lambdas/`, `tests/strings/`,
  and benchmarks migrated from 0-based to 1-based indexing.
- `packaging/publish-release.sh` and `packaging/templates/zymbol.wxs.in` updated.

### Fixed

- VM: arithmetic operations now propagate `StaticType::Float` correctly (was silently
  treating float results as Int in some compound expressions).
- Module constants: `take_variable` no longer corrupts module constants on write-back
  (was using a Unit sentinel; fix: `scope.remove(name)`).
- Limitation L3: `alias.CONST` now resolves correctly in all contexts.
- Limitation L4: `#>` export block can now appear after function definitions.
- False positive "unused variable" warnings for constants and variables listed in `#>`:
  `VariableAnalyzer` now marks exported items as used before emitting diagnostics.

### VM performance — Sprint 6A: Fused split intrinsics (2026-04-17)

New crate `zymbol-intrinsics` — pure Rust functions operating on `&str` / primitives,
zero VM types, zero boxing. Architecture mirrors CPython `Objects/unicodeobject.c`:
VM → adapter (unbox `ZyStr` → `&str`) → intrinsic fn → primitive → adapter (box → `Value`).
Circular dependencies avoided: `zymbol-intrinsics` has zero workspace dependencies.

**New crate `crates/zymbol-intrinsics/`:**
- `split.rs` — `count`, `count_str`, `first`, `last`, `join`, `join_str`, `count_where`, `parts`, `parts_str`.
- `search.rs` — `count_char`, `count_str`, `find_positions_char`, `find_positions_str`.
- `transform.rs` — `replace_char`, `replace_str`, `replace_n_char`, `replace_n_str`, `repeat`, `trim`.

**4 new fused bytecode instructions in `zymbol-bytecode`:**
- `StrSplitCount(dst, str, sep)` — fused `(s $/ sep)$#`; calls `intrinsics::split::count`, zero `Vec<Value>`.
- `StrSplitMap(dst, str, sep, fn)` — fused `(s $/ sep) $> fn`; iterates parts directly.
- `StrSplitFilter(dst, str, sep, fn)` — fused `(s $/ sep) $| fn`; no intermediate array.
- `StrSplitReduce(dst, str, sep, init, fn)` — fused `(s $/ sep) $< (init, fn)`; streaming fold.

**Compiler pattern detection (`zymbol-compiler`):**
- `compile_collection_length` detects `(s $/ sep)$#` → emits `StrSplitCount`.
- `compile_collection_map` detects `(s $/ sep) $> fn` → emits `StrSplitMap`.
- `compile_collection_filter` detects `(s $/ sep) $| fn` → emits `StrSplitFilter`.
- `compile_collection_reduce` detects `(s $/ sep) $< (init, fn)` → emits `StrSplitReduce`.
- `max_reg_used` updated with all 4 new instruction arms.

**VM dispatch (both sites) updated in `zymbol-vm`:**
- Both dispatch sites handle all 4 new instructions; `Char` and `String` separator variants dispatched.

**Benchmark (release, split-count inline vs 2-statement, 100 000 iterations):**

| Pattern | Time |
|---------|------|
| `(csv $/ ',')$#` (fused `StrSplitCount`) | 5 ms |
| `parts = csv $/ ','` ; `parts$#` (unfused) | 10 ms |

*50% reduction for the inline form. The 2-statement form cannot be fused without
dataflow analysis and still uses `StrSplit` + `ArrayLen`.*

---

### VM performance — Sprint 5G: Small String Optimization (2026-04-17)

`Value::String` payload changed from `Rc<String>` (always heap) to `ZyStr` — an 8-byte
tagged-pointer type that stores strings ≤ 7 bytes inline (no heap allocation, no atomic ops)
and falls back to a raw `Rc<String>` pointer for longer strings.

**`ZyStr` encoding (little-endian, 8 bytes):**
```
Inline (byte[7] bit7 == 1): bytes[0..len] = UTF-8 data, byte[7] = 0x80 | len
Heap   (byte[7] bit7 == 0): bytes[0..8] as u64 (LE) = raw *const String from Rc::into_raw()
```
Valid on x86-64 / arm64 where user-space pointers have bit 63 == 0.

**Changes in `crates/zymbol-vm/src/zy_str.rs` (new file):**
- `ZyStr::new(String)`: wraps the `String` directly in `Rc` (1 allocation for heap strings).
- `ZyStr::from_str_ref(&str)`: inline if ≤ 7 bytes, otherwise `Rc::new(s.to_string())`.
- `ZyStr::clone` (heap): `Rc::increment_strong_count` — single atomic op, no intermediate Rc value.
- `ZyStr::drop` (heap): `drop(Rc::from_raw(ptr))` — decrements and frees when last owner.
- `Deref<Target = str>`: all `&str` methods available on `&ZyStr` without `.as_str()` calls.
- 11 unit tests: size_is_8_bytes, inline/heap boundary, clone safety, Deref, Unicode.

**Additional micro-optimizations applied in the same sprint:**
- `StrSplit`: changed `ZyStr::new(p.to_string())` → `ZyStr::from_str_ref(p)`. Short split
  parts (≤ 7 bytes) now go inline with zero allocation.
- `ArrayRemove` (Array arm): replaced `rc_arr.as_ref().clone()` + `Rc::new(arr)` with
  `std::mem::replace` + `Rc::make_mut` — mutates the Vec in-place when refcount == 1,
  clones only when shared.
- `BuildStr` (both dispatch sites): added `String::with_capacity(sum_of_lit_lens + 4×reg_parts)`
  pre-pass to avoid reallocation during string interpolation.

**Benchmark results (VM, 5-run min, release binary):**

| Benchmark | Sprint 5F | Sprint 5G | Delta |
|-----------|-----------|-----------|-------|
| Stress core | 80 ms | 69 ms | −11 ms |
| Pattern Match | 74 ms | 43 ms | −31 ms |
| Recursion | 261 ms | 279 ms | +18 ms |
| Collections | 38 ms | 36 ms | −2 ms |
| Strings | 25 ms | 33 ms | +8 ms |
| Strings Stress | 42 ms | 56 ms | +14 ms |
| Strings Modify | 49 ms | 57 ms | +8 ms |

*Sprint 5F numbers from single-run baseline; Sprint 5G numbers from 5-run min. Net: CPU-bound
benchmarks (Stress, Pattern Match, Collections) improve; string-heavy benchmarks are neutral
to slightly worse because the benchmark strings are mostly > 7 bytes (bypass inline SSO path).*

---

### VM performance — Sprint 5F (2026-04-16)

Targeted micro-optimizations to the register VM hot paths.

**`StrReplace` char pattern — heap alloc eliminated**
- `zymbol-vm/src/lib.rs` `StrReplace`: char pattern previously built a temporary
  `String::with_capacity(4)` before calling `str::replace`. Changed to pass `char`
  directly as a Rust `Pattern`, eliminating one heap allocation per call.
- `StrReplaceN`: same problem; refactored to use a local `enum Pat { Ch(char), Str(&str) }`
  avoiding `c.to_string()` for both the `max == 0` and the bounded-replace paths.

**`Call` instruction — resize strategy confirmed optimal**
- Investigated replacing `value_stack.resize(n, Value::Unit)` + unsafe indexed overwrite
  with individual `push` calls per argument. Benchmarks showed `push` × n is slower than
  `resize` + `get_unchecked_mut` because `resize` produces a single vectorizable fill loop
  and the unsafe writes have no per-element branch overhead. Reverted; comment updated to
  document the trade-off for future reference.

**Benchmark delta (VM, 3-run avg, release binary):**

| Benchmark | Before | After | Delta |
|-----------|--------|-------|-------|
| Strings Modify | 51 ms | 49 ms | −2 ms |
| Recursion | 271 ms | 261 ms | −10 ms |
| Pattern match | 49 ms | 44 ms | −5 ms |
| Others | — | — | ±noise |

**Remaining structural gap vs Python (strings):**
`StrSplit`, `StrReplace`, and `StrReplaceN` each wrap their result in `Rc::new(String)` —
one unavoidable heap allocation per call with the current `Value` representation. Python
delegates these to C extensions with SIMD internals and no boxing. Eliminating the gap
requires Small String Optimization (SSO) in the `Value` enum — tracked for Sprint 5G.

---

### Post-release fixes (2026-04-16 review)

Six bugs and gaps identified during the v0.0.4 review session, all resolved same day.
Full record: `tests/BUG_v0.0.4.md`.

**BUG-NEW-01 — `<\` inside `#|...|` breaks NumericEval** (regression, v0.0.4)
- Introducing `BashOpen` (`<\`) caused the lexer to tokenize `<\` even inside
  NumericEval context (`#|...|`), breaking `#|<\ date +%s%N \>| / 1000000`.
- Fix: shell commands containing non-Zymbol tokens must be quoted:
  `<\ "date +%s%N" \>`. All 7 benchmark scripts updated.
- `lib_time.zy` and all benchmark string output corrected to juxtaposition (not `+`).
- All 7 Python comparison benchmarks restored to full operation.

**BUG-NEW-02 — Bool as array index not catchable by `!?`** (regression, v0.0.4)
- `arr[bool]` terminated the process with exit code 1, bypassing the `!?`/`:!`
  try/catch machinery.
- Fix (`zymbol-semantic`): `Bool` added to allowed index types so static analysis
  passes and the error reaches the runtime.
- Fix (`zymbol-vm`): `ArrayGet` changed from `as_int()?` to `raise!(...)` so the
  error is catchable in VM mode.

**BUG-NEW-03 — Cast error messages differed between WT and VM** (regression, v0.0.4)
- `##.`, `###`, `##!` on non-numeric values produced different error text in each
  execution path.
- Fix (`zymbol-interpreter/data_ops.rs`): replaced `{:?}` with a `value_type()`
  helper that yields the type name only (no value content).
- Fix (`zymbol-vm`): added `VmError::CastError { op, got }` variant; cast
  instructions now raise it instead of the generic `TypeError`.
- Both paths now emit: `"##. requires a numeric value, got String"`.

**GAP-01 — `\ var` (Explicit Lifetime End) was a no-op** (unimplemented)
- `Statement::LifetimeEnd` handler was a placeholder that did nothing; MANUAL §4
  documented it as functional.
- Fix (`zymbol-interpreter`): handler now calls `destroy_variable()`.
- Fix (`zymbol-compiler`): emits `LoadUnit(r)` and removes variable from
  `register_map`, preventing post-destroy use at compile time.

**BUG-PRE-01 — Two `cargo test` failures in `zymbol-formatter`** (pre-existing)
- `test_format_loop` and `test_format_foreach_loop` used inputs without the required
  space after `@` (`@x<10{...}` instead of `@ x<10{...}`).
- Fix: test inputs corrected; `cargo test -p zymbol-formatter` now passes 52/52.

**BUG-PRE-02 — `test_string_literal_braces` asserted wrong layer output** (pre-existing)
- The lexer stores `\{` as the `\x01` sentinel (ASCII SOH) to prevent it from being
  consumed as a string-interpolation delimiter. The test expected the post-runtime
  resolved form (`{`) from the raw lexer token.
- Fix: assertion updated to `"Use \x01curly} braces literally"` with a comment
  explaining the two-phase design.

### Test suite — v0.0.4 final state

| Suite | Result |
|-------|--------|
| `cargo test` (all crates) | **717 / 717 pass** |
| `vm_compare.sh` (WT vs VM parity) | **350 / 350 pass** |
| `run_all.sh` (7 benchmark suites) | **7 / 7 pass** |

**Benchmark results** (`run_all.sh --runs 3`, release binary):

| Benchmark | Zymbol tree-walker | Zymbol VM |
|-----------|-------------------|-----------|
| Stress core | 224 ms | — |
| Pattern match | 177 ms | — |
| Recursion (`fib(30)` + `ackermann(3,6)`) | 1 760 ms | — |
| Collections | 61 ms | 33 ms |
| Strings | 45 ms | 36 ms |
| Strings Stress | 123 ms | — |
| Strings Modify | 62 ms | — |

The recursion benchmark is dominated by `fib_rec(30)` (2.7 M recursive calls in the
tree-walker); iterative and VM paths are significantly faster.

---

## [0.0.3] — 2026-04-09

### Added

**Numeral Modes** (`#d0d9#` syntax)

Zymbol can display numbers in any of **69 Unicode digit scripts** at runtime.
The mode-switch token `#d0d9#` takes the zero-digit and nine-digit of the target
script enclosed in `#…#`. It persists until the next mode-switch in the same file.
Mode is file-local — modules never inherit or alter the caller's active script.

```zymbol
#०९#   // activate Devanagari
>> 42  ¶    // → ४२
>> 3.14 ¶   // → ३.१४

#٠٩#   // activate Arabic-Indic
>> 42 ¶     // → ٤٢

#09#   // restore ASCII
>> 42 ¶     // → 42
```

**What is affected:**
- `>>` output of `Int`, `Float`, and `Bool` values — all digits are rewritten to
  the active script.
- Boolean output: `#` prefix stays ASCII; the `0`/`1` digit adapts to the active
  script (`#१` = true in Devanagari, `#٠` = false in Arabic-Indic).
  This keeps `#0` (bool false) visually distinct from `0` (integer zero) in every
  script.

**What is NOT affected:** string content, char literals, array brackets `[]`,
tuple parentheses `()`, float decimal point (always ASCII `.`).

**Native digit literals in source code:**

Any of the 69 supported scripts can be used directly as integer literals — in
assignments, loop ranges, comparisons, and modulo operands. The lexer normalises
all scripts to the same internal integer value:

```zymbol
#०९#

n = ४२        // same as n = 42
@ i:१..१५ {  // range 1..15 in Devanagari
    ? i % १५ == ० { >> "FizzBuzz" ¶ }
    _? i % ३  == ० { >> "Fizz" ¶ }
    _? i % ५  == ० { >> "Buzz" ¶ }
    _ { >> i ¶ }
}
```

**Boolean literals in any script:**

`#` followed by the native `0` or `1` digit of any supported script lexes as a
boolean identical to ASCII `#0`/`#1`. The # prefix is always ASCII:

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
| Mathematical Bold | `#𝟎` | `#𝟏` | `#𝟎𝟗#` |
| Klingon pIqaD ¹ | `#` | `#` | `##` |

> ¹ Klingon pIqaD digits live in the ConScript Unicode Registry (CSUR) Private
> Use Area (U+F8F0–U+F8F9). They render only with a pIqaD-capable font such as
> _pIqaD-qolqoS_. Internally treated as a valid digit block; no special-casing
> in the interpreter.

**Selected supported scripts (25 of 69 shown):**

| Script | Range | Sample digits |
| ------ | ----- | ------------- |
| ASCII | U+0030–U+0039 | `0123456789` |
| Arabic-Indic | U+0660–U+0669 | `٠١٢٣٤٥٦٧٨٩` |
| Ext. Arabic-Indic | U+06F0–U+06F9 | `۰۱۲۳۴۵۶۷۸۹` |
| Devanagari | U+0966–U+096F | `०१२३४५६७८९` |
| Bengali | U+09E6–U+09EF | `০১২৩৪৫৬৭৮৯` |
| Gujarati | U+0AE6–U+0AEF | `૦૧૨૩૪૫૬૭૮૯` |
| Tamil | U+0BE6–U+0BEF | `௦௧௨௩௪௫௬௭௮௯` |
| Telugu | U+0C66–U+0C6F | `౦౧౨౩౪౫౬౭౮౯` |
| Thai | U+0E50–U+0E59 | `๐๑๒๓๔๕๖๗๘๙` |
| Tibetan | U+0F20–U+0F29 | `༠༡༢༣༤༥༦༧༨༩` |
| Myanmar | U+1040–U+1049 | `၀၁၂၃၄၅၆၇၈၉` |
| Khmer | U+17E0–U+17E9 | `០១២៣៤៥៦៧៨៩` |
| Mongolian | U+1810–U+1819 | `᠐᠑᠒᠓᠔᠕᠖᠗᠘᠙` |
| Mathematical Bold | U+1D7CE–U+1D7D7 | `𝟎𝟏𝟐𝟑𝟒𝟓𝟔𝟕𝟖𝟗` |
| Mathematical Double-struck | U+1D7D8–U+1D7E1 | `𝟘𝟙𝟚𝟛𝟜𝟝𝟞𝟟𝟠𝟡` |
| Mathematical Monospace | U+1D7F6–U+1D7FF | `𝟶𝟷𝟸𝟹𝟺𝟻𝟼𝟽𝟾𝟿` |
| Segmented/LCD | U+1FBF0–U+1FBF9 | `🯰🯱🯲🯳🯴🯵🯶🯷🯸🯹` |
| Klingon pIqaD ¹ | U+F8F0–U+F8F9 | `` _(CSUR PUA — requires pIqaD font)_ |
| _(+51 additional BMP/SMP scripts)_ | | _(see `crates/zymbol-lexer/src/digit_blocks.rs`)_ |

New crate `digit_blocks` (inside `zymbol-lexer`) maps the base codepoint for each
of the 69 registered blocks and provides `digit_value(char)` and
`digit_block_base(char)` used by both the lexer (literal normalisation) and the
interpreter (output formatting).

**Command execution operators**
- `</ path.zy />` — execute a `.zy` sub-script and capture its output.
- `<\ cmd \>` — execute a shell (bash) command and capture stdout + stderr.

**Tests**
- 71 i18n/numerals test cases covering every supported numeral system, including
  all boolean-literal and comparison-result forms across scripts.

**Tooling**
- LSP refactor: library logic extracted into `lib.rs`, `main.rs` simplified.
- MANUAL.md §18b and EBNF grammar updated to document all numeral-mode constructs.

### Changed

- Workspace version bumped to `0.0.3`.

---

## [0.0.2] — 2026-03-24

### Added

**Collection API** (arrays, tuples, strings — unified operators)
- `$+[i]` — insert at position.
- `$-` — remove first occurrence by value.
- `$--` — remove all occurrences by value.
- `$-[i]` / `$-[i..j]` / `$-[i:n]` — remove at index or range.
- `$??` — find all indices of a value.
- `$[s:n]` — count-based slice alias.
- `$^+` / `$^-` — sort ascending/descending, natural or custom comparator.

**Destructuring assignment**
- Array destructuring: `[a, b, *rest] = arr`.
- Named-tuple destructuring: `(name: n) = t`.
- Negative indices `arr[-1]` normalized in both tree-walker and VM.

**Tests**
- 20 new E2E test cases (`tests/collections/13–32`).
- 159/159 VM parity tests passing.

**Documentation**
- EBNF v2.1.0: `destructure_assign` grammar, fixed equality (`== | <>`),
  removed unimplemented `^=`, interpolation and negative-index notes.
- MANUAL.md: §11b Destructuring, negative indices, `!=` → `<>`, sort and
  destructuring in symbol reference and coverage table.
- ROADMAP.md: v0.0.2 header, 159/159 test count, version history entry.

### Changed

- Number formatting operators renamed: `c|..|` → `#,|..|`, `e|..|` → `#^|..|`.
- Export alias syntax formalized.

---

## [0.0.1] — 2026-03-22

Initial release — Zymbol-Lang interpreter v5I.

### Added

**Core language**
- Variables (`=`) and constants (`:=`), all primitive types: `Int`, `Float`,
  `String`, `Char`, `Bool`, `Array`, `Tuple`.
- Arithmetic, comparison, logical operators; compound assignment
  (`+=`, `-=`, `*=`, `/=`, `%=`, `^=`, `++`, `--`).
- String interpolation; output `>>` (multi-item juxtaposition); input `<<`;
  CLI args capture `><`.
- Control flow: `?` / `_?` / `_` (if / else-if / else).
- Match `??` with literal, range, guard `_?`, and wildcard arms.
- All loop forms: infinite, while, for-each, range with step, reverse range.
- Labeled loops with `@!` (break) and `@>` (continue).
- Functions with isolated scope; output parameters `<~` (pass by reference).
- Lambdas with implicit and explicit return; closures (outer scope capture).
- Higher-order functions: `$>` map, `$|` filter, `$<` reduce.
- Pipe operator `|>` with placeholder `_`.
- Error handling: `!?` / `:!` / `:>` try/catch/finally with typed catch.
- Module system: `#` / `#>` / `<#` with aliases and re-exports.
- Data operators: `#|x|`, `x#?`, `#.N|x|`, `#!N|x|`.
- Base literals and conversions: `0x`, `0b`, `0o`, `0d`.
- Explicit variable lifetime: `\ var`.

**Execution**
- Tree-walker interpreter (default): scope pool recycling, zero allocation per
  scope push/pop, tail-call optimization (TCO).
- Register VM (`--vm`): flat register stack, 4.4× faster than tree-walker on
  `fib(35)`, 16-byte `Value` via `Rc<T>` heap payloads.

**Tooling** (17-crate Rust workspace)
- `zymbol-cli` — `run`, `build`, `check`, `fmt`, `repl` subcommands.
- `zymbol-lsp` — Language Server Protocol via tower-lsp + tokio.
- `zymbol-formatter` — configurable indentation.
- `zymbol-repl` — interactive REPL with history.
- `zymbol-standalone` — embeds `.zy` files into Rust project templates.
- `zymbol-analyzer` — LSP analysis engine, document cache, symbol index.

**Tests**
- 88/88 E2E tests passing.
- 99/99 VM parity tests passing.
- RosettaStone i18n suite: 105 languages.
- 19 verified examples in `examples/`.

---

[0.0.9]: https://github.com/zymbol-lang/interpreter/compare/v0.0.8...v0.0.9
[0.0.8]: https://github.com/zymbol-lang/interpreter/compare/v0.0.7...v0.0.8
[0.0.7]: https://github.com/zymbol-lang/interpreter/compare/v0.0.6...v0.0.7
[0.0.6]: https://github.com/zymbol-lang/interpreter/compare/v0.0.5...v0.0.6
[0.0.5]: https://github.com/zymbol-lang/interpreter/compare/v0.0.4...v0.0.5
[0.0.4]: https://github.com/zymbol-lang/interpreter/compare/v0.0.3...v0.0.4
[0.0.3]: https://github.com/zymbol-lang/interpreter/compare/v0.0.2...v0.0.3
[0.0.2]: https://github.com/zymbol-lang/interpreter/compare/v0.0.1...v0.0.2
[0.0.1]: https://github.com/zymbol-lang/interpreter/releases/tag/v0.0.1
