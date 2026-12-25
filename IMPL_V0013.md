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

## What is measured

Pending: it is filled in when the plan is closed.
