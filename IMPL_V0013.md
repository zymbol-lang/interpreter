# Implementation Plan — v0.0.13: numbers and services

> **Status: in progress.** Branch `v0.0.13` in the 23 repositories since 2026-12-25.
>
> **The plan is `ROADMAP_V0013_ES.md`** (in Spanish, the author's working language for it): the
> decisions D-01… with what each one turned down, and the order of the work. This document is the
> account of what came of it. Where the two disagree about what was decided, the plan is right;
> about what the branch holds, the branch is.

---

## What can break a program from v0.0.12

| Before | Now | What to write |
|---|---|---|
| `10 / 3` is `3` | `3.3333333333333335`: `/` always gives a Float | `10 /! 3` where an Int is meant |
| `6 / 2` is an Int | a Float that prints `3` | `6 /! 2` for an index, a range, a slice, a count or `$*` |
| `n /= 2` leaves an Int | a Float | `n /!= 2` |
| `#.2\|1.005\|` is `1` | `1.01`: it rounds the digits as written, a half away from zero | — |
| `#!2\|0.29\|` is `0.28` | `0.29`: it cuts the digits as written | — |
| an error in `:>` replaces the one already leaving | the first one is the one that comes out | — |
| `9007199254740991 + 1` is `##Range` | `9007199254740992`: an Int goes to ±(2⁶³ − 1) | a program that used the old limit as its own compares with it |
| a JSON integer past 2⁵³ is a rounded Float; a `BIGINT` past it, a String | both are an Int, exact | — |
| `1250000000000003.25` prints `…3.3` in the Rust engines | `…3.2`, as in Python and the browser | — |
| `capa::f(x)`, where `capa` re-exports `f(n<~)`, passes without a mark | it is asked for, as in a direct call (GLB-180) | `capa::f(x<~)` |

## What landed

### What ZEBOL found (2026-12-25)

ZEBOL is a separate language that compares itself with this one through oracles, and five of the
differences it found were bugs here: ZYVM-035 (`t$+ x` on a text copied it whole every time in the
VM: 1 203 MB for 20 000 appends, now 4.6 MB for 40 000), GLB-161 (a `>>` without `¶` ran into a
`!?` on the next line), GLB-162 (`#.N`), GLB-163 and GLB-164 (`:>`). Each has its record in
`ZyDDT/HALLAZGOS/`.

### The two divisions (D-01, D-02, D-11, D-14; 2026-12-25)

- **`/`** gives a Float whatever its operands are. In the VM it is always `DivFloat`; the compiler
  knows its type, so what follows it is compiled for Floats too.
- **`/!`** takes two Ints and gives an Int cut toward zero, so that `b * (a /! b) + a % b == a`.
  It never goes through a Float: in the browser, `Math.trunc(a / b)` can give the next integer for
  large operands, so `intdiv.js` takes the remainder off first.
- **A Float under `/!`** is a `##Type` that names both types and the two ways out, and the type
  checker refuses the ones it can see before the program runs.
- **The checker names `/!`** where a Float reaches an index (an error, as before), and now also a
  range bound and an `@` count (warnings), which is what a program written for v0.0.12 meets.
- **`/!=`** is its compound, and a hot name under it starts at `1`, as under `/=`.

**The migration was read, not guessed.** A tree-walker of the previous commit, built aside with a
record of every division of two Ints it ran, was put through the corpus, the applications' suites,
the examples and the course. Its record, crossed with the 1 241 divisions the lexer finds in the 23
repositories, said which ones were integer divisions; the ones nothing runs — screens that need a
terminal — were read. 373 became `/!`. The averages of the course and of the examples stayed `/` on purpose: `85.5` is the
answer the old `85` was hiding.

Of the 751 programs of the corpus that the engines are compared on, only the 8 whose subject is
`/` changed their output.

### Integers of 64 bits (D-03, D-16 to D-19; 2026-12-25)

- **The range is ±(2⁶³ − 1).** `zymbol_common::num` holds the rule for the Rust engines: an `i64`, all of it but
  `i64::MIN`, so that `-x` never fails. `web/src/zymbol/int64.js` holds it for the browser's: a `Number` within ±(2⁵³ − 1)
  and a `BigInt` outside, one form for each value, so that small integers never meet a `BigInt`. It replaces `intdiv.js`.
- **`/` of two Ints is rounded once.** Turning both operands into Floats first rounds twice when they are large; the
  quotient is computed exactly and rounded at the end, as Python does.
- **An Int against a Float is exact** (D-16), in the comparisons, `==`, `$?`, `??`, the natural order of `$^` and the
  checker's constant conditions.
- **`#,` and `#^` write an Int by its own digits.** `std/bits` takes words of 8 bytes and widths of 63 bits (D-17).
  `std/time` keeps its own limit, ±(2⁵³ − 1) ms, which is ±287 396 years (D-18).
- **The text of a Float** is the even one of two equally near (D-19, GLB-165), which the comparison with Python found.

**How it was checked.** A generator writes programs of 1 500 random operations —arithmetic, comparisons of Int and Float,
casts, formats—, weighted towards the edges of 2⁵³ and 2⁶³, and Python says what each must print: 16 500 operations, no
difference in any of the four engines. Two cells of ZyDDT keep the edges, with the same oracle. Three differences that
v0.0.12 already had came out on the way: GLB-165, ZYJS-079 and ZYJS-080.

**The dispatch loop of the browser's VM was 1 500 bytes from a cliff.** V8 compiles a function only up to 61 440 bytes of
bytecode; `exec` had 59 941, and with this step's changes it reached 61 639. Every answer stayed right and a loop of `%`
ran 8.7 times slower. The instructions that walk a whole value went to a function of their own, `exec` has 47 155 bytes,
and `web/tests/test_vm_size.mjs` fails before the limit.

### `std/proc`, phase 1 (D-32 of v0.0.12, D-15; 2026-12-25)

- **One implementation**, `zymbol_common::proc`: both Rust engines take the arguments out of their values and put the
  answer back. Three threads of the host for each process: one feeds its input from a queue, two drain its outputs into
  buffers; a fourth waits for its end. The program never waits for the process beyond the limit it gives.
- **Nothing outlives the program.** A process leads its own group, and the groups are killed at `exit` and in the handlers
  of SIGINT, SIGTERM and SIGHUP, which then let the signal end the program as before. The leader is not reaped until
  `stop`, so its number cannot have passed to another process when the group is killed.
- **The browser refuses the import**, as it does `std/db`; `absent_in_a_browser` holds the reason, and `zymbol package`
  warns with it (W009).
- **D-15**: the family of an error that carries only a message comes from its words, and `: expected ` was not one of them.
  One rule in three places —`errkind.rs`, `zymbol.js`, `vm/machine.js`— now gives `##Type`.

### `std/web` and `net::request` (D-04, D-05, D-12, D-13, D-20 to D-24; 2026-12-25)

- **`zymbol_common::web`** is the server: up to eight threads have the connections, read each request whole and write its
  answer, and the program takes them one by one. The protocol is written here; `mio` says which socket has something.
- **Strict where HTTP lets a reader guess**: two lengths, a length and `chunked`, a folded header or a bare `\n` are a 400,
  so that a proxy in front never sees other requests in the same bytes.
- **The memory of what arrives is the server's to answer for** (D-12). A body is admitted before it is read, with what
  the others were promised, and the connections' threads raise no `##Memory` in the program. The first version did:
  the clients got their 503 and the program was stopped all the same.
- **From 256 connections to 100,000, and close to three times as fast** (2026-12-28). Until then each connection had a thread. Raising
  the number alone made it slower, because every answer woke every connection that waited; and with only its own woken,
  more than half of the program's time was the system call that woke it. Now a worker is woken only if it sleeps, the
  program takes the waiting requests all at once, and the queue of who is coming in is 4096 and not 128.
- **What this machine gives** (Ryzen 7 4800H; the server on 4 of its 8 cores and a client in Rust on the other 4; the least
  answer, 1000 connections asking without pause), in requests a second: Rust (tokio, 8 threads) 399,000; Python (uvloop, 8
  processes) 394,000; `std/web` 330,000, from 117,000 with a thread for each connection; one thread of Rust, 81,000; one
  process of Python, 72,000; Julia (`Sockets`), 33,000 to 38,000. The program's own thread spends 2.5 µs on each request:
  what is left is the system's. With 60,000 connections held it answers the same, at 0.7 KiB of memory each.
- **`zymbol_common::native`** is what a module written once takes and gives. `std/net` moved there: both Rust engines had a
  copy of it, and the host of the VM now has one function, a request and its answer.
- **Found on the way**: GLB-166 and GLB-167, both in v0.0.12.

### The four ideas put off from v0.0.12 (D-25 to D-28; 2026-12-25)

- **No function runs on a nested JavaScript call in `zymbol_vm.js`** (D-27, GAP-VMJS-001). `$^` with a comparator and the fused
  `$/` keep what they have done in their frame (`work`), and the function returns to the same instruction. Whatever waits can
  wait there, and the page gets its turns during a long sort. `exec` went down to 44 027 bytes of the 61 440 V8 compiles.
- **`t == ##]` says how it is written** (D-28), in an expression and in a pattern, with the same words in both parsers.
- **Two needed no code**: typed input was there since v0.0.7 (D-26), and the names of colors stay with the programs (D-25).
- **Found on the way**: GUIDE and the web's manuals said that color `0` is the terminal's own. It is black in the four engines.

### Nothing copies a whole collection on every turn (2026-12-29)

A load test of `std/web` with files in pieces (`zyquality/load/`) spent its time copying, and the author asked for an express
review of what costs the square of its size. `zyquality/cost/sweep.py` writes the product, 941 programs in four engines.

- **An edit is done where the collection is when nothing else holds it**, so every defect was a holder nobody needed. An
  element being edited was held by its place too: `DetachAt` makes the place let go first, and a refused edit puts it back.
  What an instruction read was held by its register: the result is now written over it (`dst_over`), which costs no
  instruction, and what is left is let go of by `let_go_of_operands` (ZYVM-036, ZYVM-038).
- **`a$+ x$+ y`** evaluates and checks each element in order (`AssertAppend`) and then adds them all (GLB-182).
- **In `zymbol.js`**, which has no counts, an element carries the collection that holds it (`by`); the mark is worth nothing
  unless every level above is held once too (ZYJS-083).
- **What stays, and why**, is `KNOWN` in the sweep: `x = f(x, v)` and an accumulator of `$<` are copies the value model asks
  for, as Python's `x + [v]` is; the front of an array is a memmove; `x#?` of an array looks at every element.
- **The suite `complexity`** asks it on every run of the gate, by exact counts, in twenty seconds.

### Any two things that are cheap alone are cheap together (2026-12-29)

The sweep was a list, and what it did not have was one spelling away from what it had. `zyquality/cost/mix.py` lists only
the parts: the operations, where in a value a collection lives, and where in a program. It asks the product of any two,
47,000 cells in a minute and a half, and the rule needs no table: if neither is quadratic alone, both together are not. Asked of v0.0.12,
429 of those cells failed 104 times.

- **`Dict` is ours** (`zymbol_common::dict`, GLB-183): slots in the order the keys came and a `hashbrown` table that says
  which. Removing empties a slot; past half of them empty, they are closed at once. No program sees a position, because a
  dictionary has none (decision 11). Reading a key costs 1 % to 7 % more instructions in the VM than v0.0.12.
- **A loop asks for one element each turn**: `IterOver`, `IterNext` and `IterNextPair` took the places of `StrChars`,
  `StrCharNext` and `IterPairs`; there are still 177 instructions.
- **An error that lands in `:!` lets go of what the body left in registers** (`let_go_of_failed`), which costs nothing
  where there is no error.
- **What a count does not see** has a mode of its own, the suite `walks`: the processor's instructions of each operation over
  1,000 elements and over 64,000, with valgrind. It is for reading everything without copying anything.
- **What this does not promise**: an operation nobody wrote in `ATOMS` is not asked. The browser's engines are asked by the
  clock and by hand (`--clock`), each operation alone.

### The four engines take the same programs and answer the same (2026-12-29)

`corpus/` compares programs that are right, and `reject/` the wrong ones somebody thought of. `zyquality/grammar/` makes
its own: corpus programs with one token changed, every run of one and two punctuation marks, every operation over every type
of value, and a thousand small programs with a golden of every diagnostic. Five suites of the gate, three minutes. They
found GLB-188 to GLB-206, ZYJS-091 to ZYJS-103, ZYTW-023, ZYTW-024 and ZYVM-042; where the engines differed, the written
grammar or a premise said which one was right.

- **A function value carries the functions of its file** (`FunctionTable`, shared by reference) and captures nothing. A call
  through a value goes through `run_function`, as one by name; the VM no longer compiles a function twice.
- **The type a register held is not used to choose an instruction** (GLB-194), only what a temporary is sure to hold.
- **Every operation works out its parts before it refuses any** (GLB-203).
- **In the browser there is one `typeOf`** in the checker, where there were six partial ones (ZYJS-092).
- **`exec` pays for what its cold arms need.** Three checks more in slices and removals made `fib_rec` 10 % slower with the
  same steps; those arms are functions now (`slice_of`, `run_to_remove`), and it is as fast as before them.
- **Three rules the four had wrong together** were decided by the author on the same day: a function owns its `_x` (GLB-208),
  does not call a lambda the file holds (GLB-209), and `$-` chains as `$+` does (GLB-207), with `$?`, `$??`, `$/` and `$*` since 2026-12-30. Of the 4,057 programs of the
  workspace two changed, both tests of the old behaviour.
- **What this does not promise**: what the four get wrong together. `ZyDDT` is for that.

## What is measured

**The cost of the 64-bit integer in the browser** (2026-12-25; CPU time, the previous engine and the new one in turn, the
best of three runs, on `zyquality/bench/big/`): `zymbol_vm.js`, ×0.967 over eight programs, from ×0.90 (`collatz`) to
×1.02 (`loop_mod`); `zymbol.js`, ×0.99 over three. Not slower.

**`std/web`** (2026-12-25, one client process on the same machine): about 10 000 requests a second over one connection,
in both engines; what a request costs is the trip and not the program.

**Sorting with a comparator in the browser** (2026-12-25, median of seven, CPU time): from 0.843 s to 0.852–0.876 s.

The rest is filled in when the plan is closed.
