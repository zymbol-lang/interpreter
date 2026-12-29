//! Bytecode definitions for Zymbol-Lang Register VM

use serde::{Deserialize, Serialize};

pub type Reg = u16;
pub type Label = u32;
pub type FuncIdx = u32;
pub type StrIdx = u32;

/// `repr(u8)`: the variant is a byte of its own at the start. Without it the
/// compiler hid it in a niche of a `Vec` capacity, and the dispatch loop of the
/// VM rebuilt it — a `movabs`, a `xor` and a `cmov` — on every instruction it
/// ran (2026-10-17).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[repr(u8)]
pub enum Instruction {
    // ── Literals ──────────────────────────────────────────────────────────
    LoadInt(Reg, i64),
    LoadFloat(Reg, f64),
    LoadBool(Reg, bool),
    LoadStr(Reg, StrIdx),
    LoadChar(Reg, char),
    LoadUnit(Reg),
    /// Load a named-function reference (type ##())
    MakeFunc(Reg, FuncIdx),
    /// Load a no-capture lambda reference (type ##->)
    MakeLambda(Reg, FuncIdx),
    /// Create a closure: dst = Closure(func_idx, upvalues captured from current frame)
    MakeClosure(Reg, FuncIdx, Vec<Reg>),

    // ── Register moves ────────────────────────────────────────────────────
    CopyReg(Reg, Reg),
    MoveReg(Reg, Reg),

    // ── Integer arithmetic ────────────────────────────────────────────────
    AddInt(Reg, Reg, Reg),
    SubInt(Reg, Reg, Reg),
    MulInt(Reg, Reg, Reg),
    DivInt(Reg, Reg, Reg),
    ModInt(Reg, Reg, Reg),
    PowInt(Reg, Reg, Reg),
    NegInt(Reg, Reg),
    AddIntImm(Reg, Reg, i32),
    SubIntImm(Reg, Reg, i32),
    MulIntImm(Reg, Reg, i32),
    CmpEqImm(Reg, Reg, i32),
    CmpNeImm(Reg, Reg, i32),
    CmpLtImm(Reg, Reg, i32),
    CmpLeImm(Reg, Reg, i32),
    CmpGtImm(Reg, Reg, i32),
    CmpGeImm(Reg, Reg, i32),

    // ── Float arithmetic ──────────────────────────────────────────────────
    AddFloat(Reg, Reg, Reg),
    SubFloat(Reg, Reg, Reg),
    MulFloat(Reg, Reg, Reg),
    DivFloat(Reg, Reg, Reg),
    PowFloat(Reg, Reg, Reg),
    NegFloat(Reg, Reg),
    IntToFloat(Reg, Reg),
    /// dst = (src as Float).round() as Int  — ##|expr| / ###expr
    FloatToIntRound(Reg, Reg),
    /// dst = (src as Float).trunc() as Int  — ##!expr
    FloatToIntTrunc(Reg, Reg),
    /// Retired in v0.0.12 (D-24) with the cast `##'`, and never emitted. The
    /// slot stays so every later instruction keeps its number: an opcode is
    /// the variant's position, which bincode writes and `web/src/zymbol/vm/`
    /// dispatches on.
    IntToChar(Reg, Reg),

    // ── String ops ────────────────────────────────────────────────────────
    ConcatStr(Reg, Reg, Reg),
    /// dst = base $++ item0 item1 …  — concat string parts, or push to array
    ConcatBuild(Reg, Reg, Vec<Reg>),
    StrLen(Reg, Reg),
    /// dst = str_reg.repeat(n_reg) → String
    StrRepeat(Reg, Reg, Reg),
    /// dst = str.split(char_reg) → Array of Strings
    StrSplit(Reg, Reg, Reg),
    /// dst = str.contains(elem_reg) → Bool  (elem is Char or String)
    StrContains(Reg, Reg, Reg),
    /// dst = str[lo_reg..=hi_reg] → String (exclusive hi like Python)
    StrSlice(Reg, Reg, Reg),
    /// (dst, src): what a for-each loop walks — one more reference to it, or
    /// `##Type` when it cannot be walked. O(1): nothing is prepared, so a loop
    /// that looks at the first element and leaves pays for one. It turned a
    /// text into an array of characters and a dictionary into one of its keys,
    /// and taking the oldest key of a dictionary, which only a loop can do,
    /// cost all of them every time (GLB-186).
    IterOver(Reg, Reg),
    /// (dst, src, cursor): dst = the element at `cursor`, which moves past it.
    /// A dictionary gives its key. The cursor is a place and not a count: a
    /// byte of a text, a slot of a dictionary, an index of an array.
    IterNext(Reg, Reg, Reg),
    /// dst = str$??pat → Array<Int>  — all char-indices where pat is found
    StrFindPos(Reg, Reg, Reg),
    /// dst = str$++[pos:text] → String  — insert text at char position
    StrInsert(Reg, Reg, Reg, Reg),
    /// dst = str$--[pos:count] → String  — remove count chars at pos
    StrRemove(Reg, Reg, Reg, Reg),
    /// dst = str$~~[pat:rep] → String  — replace all occurrences
    StrReplace(Reg, Reg, Reg, Reg),
    /// dst = str$~~[pat:rep:n] → String  — replace first n occurrences
    StrReplaceN(Reg, Reg, Reg, Reg, Reg),
    /// Interpolated string: dst = build string from parts stored in field_regs
    /// field_regs: alternating literal StrIdx / variable Reg
    /// Encoded as: BuildStr(dst, Vec<StringPart>)
    BuildStr(Reg, Vec<BuildPart>),

    // ── Comparison ────────────────────────────────────────────────────────
    CmpEq(Reg, Reg, Reg),
    CmpNe(Reg, Reg, Reg),
    CmpLt(Reg, Reg, Reg),
    CmpLe(Reg, Reg, Reg),
    CmpGt(Reg, Reg, Reg),
    CmpGe(Reg, Reg, Reg),

    // ── Logical ──────────────────────────────────────────────────────────
    And(Reg, Reg, Reg),
    Or(Reg, Reg, Reg),
    Not(Reg, Reg),
    /// `dst = src is an Int` — the runtime type test that lets `@ <expr>`
    /// pick between the TIMES and the WHILE form the way the tree-walker does.
    IsInt(Reg, Reg),
    /// `dst = src`, but only if `src` is a Bool. A loop specifier is a count
    /// (Int) or a condition (Bool); anything else raises rather than being
    /// coerced through truthiness, which no two engines agreed on.
    AsLoopCond(Reg, Reg),

    // ── Control flow ─────────────────────────────────────────────────────
    Jump(Label),
    JumpIf(Reg, Label),
    JumpIfNot(Reg, Label),
    /// The jump of `?` and `_?`: taken on `#0`, fallen through on `#1`, and a
    /// `##Type` error on anything else. There is no truthiness (GLB-121):
    /// `JumpIfNot` read an Array as true where the tree-walker read it as
    /// false, and neither is an answer the language gives.
    JumpIfNotCond(Reg, Label),
    /// The end of one pass of a counted loop (`@ i:a..b:s`, `@ n`), in one
    /// dispatch (2026-10-17): (counter, end, step, forward, body). Moves the
    /// hidden counter one step — up when `forward` is `#1`, down otherwise —
    /// and jumps back to the body while it is still within the inclusive
    /// bound; past it, falls through out of the loop. The step that would
    /// leave the bound is never stored, so a range that ends at the largest
    /// integer does not overflow on its way out (ZYVM-029). It replaced seven
    /// dispatches per pass: the direction was asked twice on every one.
    RangeStep(Reg, Reg, Reg, Reg, Label),
    /// The end of one pass of a for-each, in one dispatch (2026-10-17):
    /// (index, length, body). The 1-based index moves on and the loop goes back
    /// to the body while it is still within the length; past it, falls through
    /// out of the loop. The test at the top of every pass, and its jump back,
    /// were four dispatches.
    IterStep(Reg, Reg, Label),

    // ── Functions ─────────────────────────────────────────────────────────
    Call(Reg, FuncIdx, Vec<Reg>),
    TailCall(FuncIdx, Vec<Reg>),
    Return(Reg),
    /// Call a function/lambda stored in a register (for lambdas as values)
    CallDynamic(Reg, Reg, Vec<Reg>),
    /// Call a stdlib native function; builtin_id is a constant from the `builtins` module
    CallBuiltin(Reg, u16, Vec<Reg>),

    // ── I/O ──────────────────────────────────────────────────────────────
    Print(Reg),
    PrintNewline,
    /// Set active numeral mode; `base` is the block base codepoint of the script.
    SetNumeralMode(u32),

    // ── Arrays ───────────────────────────────────────────────────────────
    NewArray(Reg),
    ArrayPush(Reg, Reg),
    ArrayGet(Reg, Reg, Reg),
    ArraySet(Reg, Reg, Reg),
    ArrayLen(Reg, Reg),
    ArrayRemove(Reg, Reg),
    /// Remove first occurrence of val from arr in-place ($-)
    ArrayRemoveValue(Reg, Reg),
    /// Remove all occurrences of val from arr in-place ($--)
    ArrayRemoveAll(Reg, Reg),
    /// Insert val at position idx in arr in-place ($+[i])
    ArrayInsert(Reg, Reg, Reg),
    /// Remove elements [lo..hi) from arr in-place ($-[lo..hi]); hi_reg = lo_reg + 1
    ArrayRemoveRange(Reg, Reg),
    /// `coll$-[start:count]` — the COUNT form, kept apart from
    /// `ArrayRemoveRange` for the same reason `ArraySliceCount` is kept apart
    /// from `ArraySlice`: folding the count into an end loses it. `$-[1:-1]`
    /// arrived as an end of -1 and was reported as one, and `$-[1:0]` arrived
    /// as an end of 0 and was refused, where removing nothing is what it asks
    /// for. `lo_reg + 1` holds the count, not an end.
    ArrayRemoveCount(Reg, Reg),
    /// dst = arr.contains(elem)
    ArrayContains(Reg, Reg, Reg),
    /// dst = arr[lo..hi] (exclusive hi, like Python slicing)
    ArraySlice(Reg, Reg, Reg),
    /// `coll$[start:count]` — the COUNT form, kept apart from `ArraySlice`
    /// because a count never reverses: `$[2:0]` is the empty slice and
    /// `$[2..1]` is two elements backwards (D3, step 4.4). `lo_reg + 1` holds
    /// the count, not an end.
    ArraySliceCount(Reg, Reg, Reg),
    StrSliceCount(Reg, Reg, Reg),
    /// `$>`, `$|` and `$<` run on the VM's own frames instead of re-entering
    /// its loop from Rust for every element, as `ArrayMap`/`ArrayFilter`/
    /// `ArrayReduce` did (2026-10-17). (dst, collection, callable, kind — 0
    /// map, 1 filter, 2 reduce): checks the callable and the collection, in
    /// the order and the words those used, and writes the items to walk as an
    /// array.
    HofItems(Reg, Reg, Reg, u8),
    /// One turn of `$>`/`$|`/`$<`, in one dispatch: (kind, items, idx, acc,
    /// out, keep, callable). Gathers what the previous call returned (into the
    /// results, or the kept element, or the accumulator), and either calls the
    /// lambda on the next item — leaving ITSELF as the place to return to, so
    /// the callee's `Return` runs it again — or, past the last item, falls
    /// through to the next instruction.
    HofNext(u8, Reg, Reg, Reg, Reg, Reg, Reg),
    /// (dst, collection walked, results): the results in the collection's shape.
    HofRebuild(Reg, Reg, Reg),
    /// Fused: dst = (str $/ sep)$#  — count parts, zero Vec<Value> (via intrinsics::split::count)
    StrSplitCount(Reg, Reg, Reg),
    /// Fused: dst = (str $/ sep) $> fn  — no intermediate Vec<Value>
    StrSplitMap(Reg, Reg, Reg, Reg),
    /// Fused: dst = (str $/ sep) $| fn  — filter parts without materializing split
    StrSplitFilter(Reg, Reg, Reg, Reg),
    /// Fused: dst = (str $/ sep) $< (init, fn)  — reduce over parts directly
    StrSplitReduce(Reg, Reg, Reg, Reg, Reg),
    /// HOF: dst = arr.sort(ascending, opt_func_reg)
    /// ascending: true=$^+, false=$^-; func_reg=u8::MAX means natural order
    ArraySort(Reg, Reg, bool, Reg),

    // ── Destructuring ────────────────────────────────────────────────────
    /// Check a destructuring pattern's shape against the value it received:
    /// `true` demands a tuple `( … )`, `false` an array `[ … ]`. Errors on a
    /// mismatch instead of reinterpreting the value (REFERENCE.md L32).
    DestructureCheck(Reg, bool),
    /// Refuse a range loop's step unless it is a positive Int. The loop adds
    /// the step's magnitude in the range's own direction, so 0 never advances
    /// and a negative one walks away from the end: without this both never
    /// terminate (GLB-014 A). A Float step is a ##Type (GLB-014 B).
    LoopStepCheck(Reg),
    /// Refuse a range loop whose bounds are not both Int (GLB-014 B).
    LoopBoundsCheck(Reg, Reg),
    /// Refuse a call whose callee is not a function or a lambda, worded as the
    /// tree-walker words it: `true` for a pipe (`pipe operator requires a
    /// callable function or lambda`), `false` for a call on an expression
    /// (`expression is not callable`). Both used to fall to `CallDynamic`'s
    /// generic `this needs Function and got Int` (step 3.5b).
    CallableCheck(Reg, bool),
    /// `name(…)` where `name` holds something that is not a function. Carries
    /// the name so the message can say it: `'v' is not a function`. Separate
    /// from `CallableCheck` because that one has no name to print — its callee
    /// is an expression (GLB-034, decided 2026-09-22).
    CallableCheckNamed(Reg, StrIdx),
    /// The bounds of a navigation range (`v[1>a..b]`), checked BEFORE the loop
    /// walks them. `reg + 1` holds the end. Without it the loop simply asked
    /// `ArrayGet` for position 0 and the reader got `index 0 is invalid` — true
    /// for a plain index, and for `v[1>-1..2]` plainly false, since -1 is not 0.
    NavRangeCheck(Reg),
    /// One step of a navigation READ (`v[1>k]`), checked before its `ArrayGet`:
    /// a position into a dictionary, or a step that is neither Int nor String,
    /// is refused in the navigation's words (step P4-3).
    NavStepCheck(Reg, Reg),
    /// Refuse a written `>>~` slot that is not an Int (GLB-018 B). `true` also
    /// admits a Tuple: a lone slot may hold the whole dense position.
    OutputSlotCheck(Reg, bool),
    /// dst = +src: an Int or a Float as it is, anything else refused
    /// (GLB-019 B). Emitted only when src is not known to be numeric.
    Pos(Reg, Reg),
    /// `\ name` on a function local: its slot is marked destroyed at RUN time
    /// and emptied. Only for names some `\` in the body names — whether that
    /// `\` executes is not decidable when it is compiled (ZYVM-005).
    DestroyLocal(Reg, u16),
    /// Raise `use after destruction` if the slot was destroyed. Emitted before
    /// a read of a name some `\` in the body names, and only then.
    CheckAlive(Reg, u16),
    /// An assignment gives a destroyed name a life again: clear its mark.
    Revive(Reg),
    /// dst = the remainder of src from 1-based index `idx`: Unit when nothing is
    /// left, the bare element when exactly one is, and a collection when several
    /// are — keeping src's own shape (REFERENCE.md L33).
    DestructureAbsorb(Reg, Reg, u32),

    /// `(dst, src, from, trailing)` — bind a `*rest` that has `trailing` named
    /// items after it, mirroring the tree-walker's `bind_positional`.
    ///
    /// The trailing names are entitled to their share **only if the elements
    /// reach that far**. When they do not, the rest takes everything that is
    /// left and the trailing names get `Unit`: destructuring goes left to right
    /// and stops where the values stop (DM-24, decided 2026-08-19).
    ///
    /// The VM used to subtract `trailing` unconditionally and index the trailing
    /// names from the END, so `[d0, *dR, d9] = [1, 2]` gave `dR=[] d9=2` while
    /// the other two engines gave `dR=[2] d9=`.
    DestructureRest(Reg, Reg, u32, u32),

    /// `(dst, src, k, from, trailing)` — bind the item `k` places from the end
    /// of a pattern that has a `*rest`, under the same rule: the value only if
    /// the elements reach that far, `Unit` otherwise. With `k` 0, the `from`-th
    /// item from the front: a name before the rest, or before the last.
    DestructureTail(Reg, Reg, u32, u32, u32),

    // ── Tuples ───────────────────────────────────────────────────────────
    /// Build a positional tuple: dst = (regs[0], regs[1], ...)
    MakeTuple(Reg, Vec<Reg>),

    // ── Named tuples ─────────────────────────────────────────────────────
    /// Build a named tuple from field values; field names in string pool
    MakeNamedTuple(Reg, Vec<StrIdx>, Vec<Reg>),
    /// dst = named_tuple.field_name (or positional index)
    NamedTupleGet(Reg, Reg, StrIdx),
    /// Refuse anything that is not a dictionary, with the message a FAILED
    /// PATTERN needs. A `#(k: n) = d` destructure compiles to one
    /// `NamedTupleGet` per field, which cannot tell itself apart from a plain
    /// `d.k`, so the two raised the same text where the tree-walker raises two.
    RequireDict(Reg),
    /// Refuse a logical operand that is not a Bool — the guard `&&` / `||` need
    /// BEFORE their short-circuit jump. `true` is `&&`, `false` is `||`, and
    /// the flag is only there to spell the operator in the message.
    ///
    /// ZYVM-001: the short-circuit reads the left operand through truthiness,
    /// so `0 && #1` answered `#0` and never reached `And` to be refused. The
    /// jump cannot do the checking itself — it is the one loops and `??` share.
    /// (`? 7 { … }` has had a jump of its own, `JumpIfNotCond`, since GLB-121.)
    RequireBool(Reg, bool),

    // ── Pattern match ─────────────────────────────────────────────────────
    MatchInt(Reg, i64, Label),
    MatchRange(Reg, i64, i64, Label),
    /// `'a'..'m' =>`: a Char in the range, inclusive; anything else is the
    /// tree-walker's `range pattern type mismatch` (ZYVM-032).
    MatchCharRange(Reg, char, char, Label),
    MatchStr(Reg, StrIdx, Label),
    MatchBool(Reg, bool, Label),

    // ── Data ops ─────────────────────────────────────────────────────────
    /// dst = parse_number(str) → Int or Float
    NumericEval(Reg, Reg),
    /// dst = (type_symbol_str, len, value) tuple
    TypeOf(Reg, Reg),
    /// dst = Bool(true) if src is an Array, false otherwise
    IsArray(Reg, Reg),
    /// Base conversion: 0x|expr|, 0b|expr|, 0o|expr|, 0d|expr|
    /// prefix: 2=binary, 8=octal, 10=decimal, 16=hex
    BaseConvert(Reg, Reg, u8),

    // ── Try/catch ────────────────────────────────────────────────────────
    //
    // A frame keeps ONE armed handler, and each `!?` saves the one it replaces
    // in a register of its own, so nesting costs a register and no allocation.
    // An error that reaches a handler becomes PENDING, tagged with that
    // register, until a clause handles it or the `!?` ends and raises it again.
    // Until GLB-010 there was one handler and no pending error, so a `!?` could
    // not nest, a filter could not let an error through, and a `:>` could not
    // finish with the error still alive.
    //
    // `:>` has no opcode: the compiler emits the block where the normal path
    // falls into it, and a copy at every `@!`, `@>` and `<~` that leaves the
    // `!?` early.
    /// Arm the handler at `Label`; save the one it replaces in `Reg`.
    TryBegin(Label, Reg),
    /// The protected region ended normally: re-arm the handler saved in `Reg`.
    TryEnd(Reg),
    /// The first instruction at a handler. Re-arms the handler saved in the
    /// first `Reg`, makes the error in flight pending under that register's tag,
    /// and writes its value (`_err`) into the second `Reg`.
    TryLand(Reg, Reg),
    /// Load the kind of the pending error ("IO", "Index", "Type", "Div", "_") into dst
    LoadErrorKind(Reg),
    /// A clause matched: the error pending under the tag `Reg` is handled.
    TryHandled(Reg),
    /// The `!?` ends: if an error is still pending under the tag `Reg`, raise
    /// it again, from the instruction that first raised it.
    TryRethrow(Reg),

    // ── Shell execution ───────────────────────────────────────────────────
    /// Execute a shell command; parts work like BuildStr (literals and registers)
    BashExec(Reg, Vec<BuildPart>),
    /// Execute a Zymbol script (</ path />); raises VmError if exit code != 0
    Execute(Reg, Vec<BuildPart>),

    // ── Format ops ───────────────────────────────────────────────────────
    /// Format number with thousands separators: #,|expr| / #,.N|expr| / #,!N|expr|
    /// precision_kind: 0 = none, 1 = round, 2 = truncate; precision_n: N (0 if kind=none)
    FmtThousands(Reg, Reg, u8, u32),
    /// Format number in scientific notation: #^|expr| / #^.N|expr| / #^!N|expr|
    /// precision_kind: 0 = none, 1 = round, 2 = truncate; precision_n: N (0 if kind=none)
    FmtScientific(Reg, Reg, u8, u32),

    // ── Precision ops ────────────────────────────────────────────────────
    /// Round dst = #.precision|src|  (standard rounding)
    RoundFloat(Reg, Reg, u32),
    /// The same four operations with the decimal count taken from a register
    /// instead of an immediate: `#,.n|x|`, `#.n|x|`, … (GAP-ZYB-001).
    ///
    /// Separate opcodes rather than making the count a register everywhere: a
    /// written count is the overwhelmingly common case and stays one operand
    /// wide, with no register spent and no load before it.
    FmtThousandsDyn(Reg, Reg, u8, Reg),
    FmtScientificDyn(Reg, Reg, u8, Reg),
    RoundFloatDyn(Reg, Reg, Reg),
    TruncFloatDyn(Reg, Reg, Reg),
    /// Truncate dst = #!precision|src|  (floor toward zero)
    TruncFloat(Reg, Reg, u32),

    // ── Error check ──────────────────────────────────────────────────────
    /// dst = src$!  → Bool: #1 if src is an error value, #0 otherwise
    IsError(Reg, Reg),
    /// dst = ##Kind(msg) → a soft error value; the kind is in the string pool,
    /// the message a register that must hold a String (GAP-GOL-003)
    MakeError(Reg, StrIdx, Reg),
    /// dst = src is an error of the kind in the string pool → Bool (`##Kind` pattern)
    ErrorKindIs(Reg, Reg, StrIdx),
    /// dst = the message of the error in src → String (`##Kind(m)` binding)
    ErrorMessage(Reg, Reg),

    /// Raise a runtime error with message from string pool (for deferred errors)
    RaiseError(StrIdx),

    // ── Output param writeback ────────────────────────────────────────────
    /// Before a Call: pairs of (callee_param_idx, caller_dst_reg) for output params.
    /// On Return, callee's param registers are written back to caller's dst registers.
    SetupOutputWriteback(Vec<(u16, Reg)>),
    /// Just before an edit of module state `g` whose receiver was loaded into
    /// `reg`: if the slot still holds that same value, the slot lets go of it,
    /// so the register is its only owner and the edit writes in place. The VM
    /// puts it back if the edit fails; `StoreGlobal` ends the detachment.
    DetachGlobal(u16, Reg),

    // ── Module global vars ────────────────────────────────────────────────
    /// Load a module-level global variable: dst = global_vars[idx]
    LoadGlobal(Reg, u16),
    /// Store to a module-level global variable: global_vars[idx] = src
    StoreGlobal(u16, Reg),
    /// `\ name` on a global: end its life, and remember the name so a later
    /// read can say what happened (GLB-008). Removing the compiler's register
    /// binding was not enough — a file variable also lives in `global_vars`, so
    /// the next read found it there and `\` did nothing at all.
    /// Operands: global index, interned name.
    DestroyGlobal(u16, u16),

    // ── TUI primitives ───────────────────────────────────────────────────
    /// @~ N — sleep N milliseconds (ms value in reg)
    Sleep(Reg),
    /// >>! — clear terminal screen (no registers)
    ClearScreen,
    /// >>? — query terminal size → Value::Tuple([rows, cols]) stored in dst
    QueryTerminalSize(Reg),
    /// <<| var / <<|? var — read one key → Value::Char in dst; blocking flag
    ReadKey(Reg, bool),
    /// << var / << "prompt" var / << #|var| / << <typespec> "prompt" var
    /// read a line from stdin → store in dst.
    /// prompt_reg: Some(r) = print register r as prompt before reading; None = no prompt
    /// kind: how to validate/coerce the line (and whether to re-prompt). See `InputKind`.
    ReadLine(Reg, Option<Reg>, InputKind),
    /// >>~ pos > items — positioned output (pos tuple in r_pos, items in Vec<Reg>)
    PrintAt(Reg, Vec<Reg>),
    /// >>| { } — enter alternate screen + raw mode
    EnterTui,
    /// >>| { } — leave alternate screen + disable raw mode
    ExitTui,

    // ── Hot variable initialization ───────────────────────────────────────
    /// `HotInit(dst, born, neutral)`: the first use of a name marked `°`. While
    /// `born` holds `##_`, `dst` is given the neutral element and `born` becomes
    /// `#1`; after that it does nothing. `born` is a register of its own because
    /// `##_` is a value `dst` can hold.
    HotInit(Reg, Reg, HotNeutral),
    /// `HotCheck(born, name)`: a read of a hot name where its first use may not
    /// have run. Raises "'name' is undefined" while `born` holds `##_`.
    HotCheck(Reg, StrIdx),

    // ── CLI args ─────────────────────────────────────────────────────────
    /// dst = Array of CLI arguments passed after the script path (argv[1..])
    LoadCliArgs(Reg),

    // ── Functional update ($~) ───────────────────────────────────────────
    /// Functional update through an index path: dst holds a copy of the root
    /// collection; idx_path holds an Array of step indices (Int for arrays,
    /// tuples, and named tuples; String for a named-tuple field name).
    /// Walks the path, replaces the addressed element with val, and leaves the
    /// new collection in dst. Handles Array, Tuple, and NamedTuple at every
    /// level — mirrors the tree-walker's `$~` semantics (arr[i]$~, t[i]$~,
    /// nt["field"]$~, and deep arr[i>j>…]$~).
    DeepSet(Reg, Reg, Reg), // (dst_root, idx_path, val)
    /// `DeepSet` for the *in-place* surface form — `t[i]$~ val` written as a
    /// statement — which is not the same statement as the functional
    /// `new = t[i]$~ val` even though the parser desugars both into a
    /// `CollectionUpdate`.
    ///
    /// The difference only matters for a positional tuple: a tuple is immutable
    /// (GUIDE.md § 12), so the statement has to be refused while `new = t[i]$~
    /// val` has to work — it derives a second tuple and leaves the first alone.
    /// The tree-walker tells them apart by `AssignSugar::InPlaceEdit`; the
    /// compiler used to drop that field, so both forms reached `DeepSet` and the
    /// VM silently modified the tuple (`DM-16`).
    ///
    /// Refuses `Value::Tuple` at the root of the path, in the tree-walker's exact
    /// words. Everything else behaves as `DeepSet`.
    /// `(dst_root, idx_path, val, target_name)` — `target_name` is the pool
    /// index of the assigned variable's name, carried for one reason: the
    /// refusal has to be spelled in the tree-walker's exact words, and a
    /// register has no name.
    DeepSetInPlace(Reg, Reg, Reg, StrIdx),
    /// `DeepSet` of a path of one step, the step in a register of its own:
    /// `(dst_root, index, val)`. `v[i]$~ x` and `d.k$~ x` built a one-element
    /// array on the heap for every edit to carry the step (2026-10-17).
    SetOne(Reg, Reg, Reg),
    /// `DeepSetInPlace` of a path of one step: `(dst_root, index, val, target_name)`.
    SetOneInPlace(Reg, Reg, Reg, StrIdx),

    /// `IterNext` for a `@ (a, b):x` loop: a DICTIONARY gives `(key, value)`
    /// instead of the bare key. `@ k:d` keeps yielding keys (decision 8); the
    /// pattern form is what asks for both, and the pair is the language's own
    /// answer to "several values that travel together".
    IterNextPair(Reg, Reg, Reg),

    /// `(receiver, name)` — refuse an in-place edit on a positional tuple.
    ///
    /// Emitted once, at the top of a bare `$` edit statement, for every editing
    /// operator that is not `$~` (which guards itself through `DeepSetInPlace`
    /// because it already holds the root in a register). Immutability is a
    /// property of the value and not of the operator, so `$+`, `$-`, `$^`… all
    /// share this one check rather than each carrying its own exception.
    ///
    /// `name` is the pool index of the receiver's name, so the refusal is
    /// spelled in the tree-walker's exact words.
    AssertMutable(Reg, StrIdx),

    // ── Terminal, appended ────────────────────────────────────────────────
    /// <<| var, mods / <<|? var, mods — read one key → Value::Char in the
    /// first register and its modifiers (Shift 1, Alt 2, Ctrl 4) → Value::Int
    /// in the second (D-14); blocking flag. Placed here rather than beside
    /// `ReadKey` so that no opcode before it was renumbered.
    ReadKeyMods(Reg, Reg, bool),
    /// >>~ (row, col) / >>~ pos with nothing to print — the register holds the
    /// place, a tuple of two Ints: the terminal's cursor is shown there, and
    /// (0, 0) hides it (D-16). Refused outside `>>|`.
    ShowCursor(Reg),

    // ── Try/catch: which of two errors leaves ────────────────────────────
    /// A `:>` failed (`cleanup` is its tag). If its `!?` was already carrying
    /// an error — pending under `save` or `guard` — the new one is dropped and
    /// the first leaves: it is the cause (D-07). `TryCause(cleanup, save, guard)`.
    TryCause(Reg, Reg, Reg),

    // ── Editing an element of a collection, appended ─────────────────────
    /// Just before an edit of the element at `step` of the collection in `root`,
    /// read into `elem`: if its place still holds that same value, the place
    /// lets go of it, so `elem` is its only owner and the edit writes in place.
    /// `deep` says that `step` holds the whole path as an array. The `SetOne` or
    /// `DeepSet` that follows ends the detachment, and the VM puts the element
    /// back if the edit fails: `DetachAt(root, step, elem, deep)`.
    DetachAt(Reg, Reg, Reg, bool),
    /// Of several appends in one statement, `s$+ a$+ b`: refuse what
    /// `ArrayPush` would, in its words, and append nothing. All of them are
    /// asked before the first is done: `AssertAppend(receiver, element)`.
    AssertAppend(Reg, Reg),

    // ── Halt ─────────────────────────────────────────────────────────────
    Halt,
}

/// Neutral element kind for hot-definition variables (x°)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HotNeutral {
    Int,    // 0
    IntOne, // 1  (multiplicative identity: *=, /=)
    Array,  // []
    String, // ""
}

/// Part of a BuildStr instruction
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum BuildPart {
    /// A literal string from the string pool
    Lit(StrIdx),
    /// A register whose value gets to_string()'d
    Reg(Reg),
}

/// How a `ReadLine` should validate and coerce the line it reads. Mirrors the
/// tree-walker's `InputCast`; the typed variants re-prompt until the input is valid.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum InputKind {
    /// Store the trimmed line verbatim as a String.
    Raw,
    /// Legacy `#|var|`: parse to Int/Float, falling back to String.
    Numeric,
    /// `##.` — any valid floating-point number → Float.
    Float,
    /// `##.(total, decimals)` — fixed-format decimal → Float.
    Decimal { total: u32, decimals: u32 },
    /// `###` / `###(n)` — integer with at most `max_digits` digits → Int.
    Int { max_digits: Option<u32> },
    /// `##"` / `##"(n)` — string of at most `max` characters → String.
    Text { max: Option<u32> },
    /// `##'` — exactly one character → Char.
    Char,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Chunk {
    pub name: String,
    pub instructions: Vec<Instruction>,
    pub num_registers: u16,
    pub num_params: u16,
    /// Where each instruction came from, one entry per instruction.
    ///
    /// A runtime error otherwise names a message and nothing else, and a
    /// program of five modules gives no way to guess which file it came from.
    /// The compiler stamps the statement being compiled onto every instruction
    /// it emits, so the VM can answer the question from the instruction pointer
    /// it already has.
    #[serde(default)]
    pub src: Vec<SrcPos>,
}

/// The source position an instruction was compiled from. `file` indexes
/// `CompiledProgram::files`; a chunk compiled before this existed has an empty
/// `src`, which reads as "unknown" rather than as line 0.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct SrcPos {
    pub file: u16,
    pub line: u32,
    pub column: u32,
}

impl Chunk {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            instructions: Vec::new(),
            num_registers: 0,
            num_params: 0,
            src: Vec::new(),
        }
    }
}

/// Initial value for a module-level global variable
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum GlobalInit {
    Int(i64),
    Float(f64),
    Bool(bool),
    Char(char),
    Str(String),
    Unit,
    /// `[1, 2, 3]` as module state. The three collection variants are
    /// recursive, so a dictionary of dictionaries — which is the shape of a
    /// decoded JSON object — is one initializer, materialized once when the VM
    /// starts and never re-evaluated.
    Array(Vec<GlobalInit>),
    /// `(1, 2)` — the positional tuple.
    Tuple(Vec<GlobalInit>),
    /// `(a: 1, b: 2)` — the dictionary, in declaration order, which is the
    /// order it iterates in.
    Dict(Vec<(String, GlobalInit)>),
}

/// Builtin function IDs — shared between compiler (emit site) and VM (dispatch).
pub mod builtins {
    // std/math functions
    pub const SQRT:    u16 = 0;
    pub const EXP:     u16 = 1;
    pub const LN:      u16 = 2;
    pub const LOG:     u16 = 3;
    pub const POW:     u16 = 4;
    pub const SIN:     u16 = 5;
    pub const COS:     u16 = 6;
    pub const TAN:     u16 = 7;
    pub const ASIN:    u16 = 8;
    pub const ACOS:    u16 = 9;
    pub const ATAN:    u16 = 10;
    pub const ATAN2:   u16 = 11;
    pub const TANH:    u16 = 12;
    pub const SINH:    u16 = 13;
    pub const COSH:    u16 = 14;
    pub const SIGMOID: u16 = 15;
    pub const ABS:     u16 = 16;
    pub const MAX:     u16 = 17;
    pub const MIN:     u16 = 18;
    pub const FLOOR:   u16 = 19;
    pub const CEIL:    u16 = 20;
    pub const ROUND:   u16 = 21;
    // std/random functions
    pub const RAND_ENTERO:   u16 = 100;
    pub const RAND_RANGO:    u16 = 101;
    pub const RAND_PESO_F64: u16 = 102;
    pub const RAND_SEMILLA:  u16 = 103;
    // std/json functions
    pub const JSON_DECODE:     u16 = 200;
    pub const JSON_ENCODE:     u16 = 201;
    pub const JSON_DECODE_MAP: u16 = 202;
    // std/io functions
    pub const IO_READ:       u16 = 300;
    pub const IO_WRITE:      u16 = 301;
    pub const IO_APPEND:     u16 = 302;
    pub const IO_EXISTS:     u16 = 303;
    pub const IO_DELETE:     u16 = 304;
    pub const IO_LIST:       u16 = 305;
    pub const IO_MKDIR:      u16 = 306;
    pub const IO_READ_BYTES:  u16 = 307;
    pub const IO_WRITE_BYTES: u16 = 308;
    pub const IO_READ_LINES:    u16 = 309;
    pub const IO_READ_BYTES_AT: u16 = 310;
    // std/net functions
    pub const NET_GET:       u16 = 400;
    pub const NET_POST:      u16 = 401;
    pub const NET_POST_JSON: u16 = 402;
    pub const NET_HEAD:      u16 = 403;
    pub const NET_TIMEOUT:   u16 = 404;
    pub const NET_REQUEST:   u16 = 405;
    pub const NET_REQUEST_BYTES: u16 = 406;
    // std/db functions (vendor-neutral via ODBC)
    pub const DB_CONNECT:      u16 = 500;
    pub const DB_DISCONNECT:   u16 = 501;
    pub const DB_EXEC:         u16 = 502;
    pub const DB_QUERY:        u16 = 503;
    pub const DB_QUERY_ONE:    u16 = 504;
    pub const DB_QUERY_VALUE:  u16 = 505;
    pub const DB_TX:           u16 = 506;
    pub const DB_BEGIN:        u16 = 507;
    pub const DB_COMMIT:       u16 = 508;
    pub const DB_ROLLBACK:     u16 = 509;
    pub const DB_SAVEPOINT:    u16 = 510;
    pub const DB_RELEASE:      u16 = 511;
    pub const DB_ROLLBACK_TO:  u16 = 512;
    pub const DB_EXEC_SCRIPT:  u16 = 513;
    pub const DB_TABLE_EXISTS: u16 = 514;
    // std/term functions (terminal display metrics)
    pub const TERM_WIDTH:     u16 = 600;
    pub const TERM_PAD_LEFT:  u16 = 601;
    pub const TERM_PAD_RIGHT: u16 = 602;
    pub const TERM_CENTER:    u16 = 603;
    pub const TERM_TRUNCATE:  u16 = 604;
    // std/time functions (the clock and the civil calendar)
    pub const TIME_NOW:    u16 = 700;
    pub const TIME_TODAY:  u16 = 701;
    pub const TIME_PARTS:  u16 = 702;
    pub const TIME_OF:     u16 = 703;
    pub const TIME_FORMAT: u16 = 704;
    pub const TIME_ADD:    u16 = 705;
    pub const TIME_DIFF:   u16 = 706;
    // std/text functions (case, D-18)
    pub const TEXT_UPPER:  u16 = 800;
    pub const TEXT_LOWER:  u16 = 801;
    pub const TEXT_FOLD:   u16 = 802;
    pub const TEXT_GRAPHEMES: u16 = 803;
    pub const TEXT_UTF8:   u16 = 804;
    pub const TEXT_FROM_UTF8: u16 = 805;
    // std/bits functions (the bits of an integer, words of bytes, D-28)
    pub const BITS_AND:     u16 = 900;
    pub const BITS_OR:      u16 = 901;
    pub const BITS_XOR:     u16 = 902;
    pub const BITS_SHL:     u16 = 903;
    pub const BITS_SHR:     u16 = 904;
    pub const BITS_NOT:     u16 = 905;
    pub const BITS_TO_LE:   u16 = 906;
    pub const BITS_TO_BE:   u16 = 907;
    pub const BITS_FROM_LE: u16 = 908;
    pub const BITS_FROM_BE: u16 = 909;
    pub const BITS_SIGNED:  u16 = 910;
    // std/mem functions (the memory a program has, read live, D-35)
    pub const MEM_AVAILABLE: u16 = 1000;
    pub const MEM_RESERVE:   u16 = 1001;
    pub const MEM_USED:      u16 = 1002;
    pub const MEM_TOTAL:     u16 = 1003;
    // std/proc functions (another program, started and talked to, D-32 of v0.0.12)
    pub const PROC_START:       u16 = 1100;
    pub const PROC_WRITE:       u16 = 1101;
    pub const PROC_READ:        u16 = 1102;
    pub const PROC_READ_ERR:    u16 = 1103;
    pub const PROC_CLOSE_INPUT: u16 = 1104;
    pub const PROC_WAIT:        u16 = 1105;
    pub const PROC_STOP:        u16 = 1106;
    // std/web functions (a web service, D-04 of v0.0.13)
    pub const WEB_LISTEN:       u16 = 1200;
    pub const WEB_NEXT:         u16 = 1201;
    pub const WEB_REPLY:        u16 = 1202;
    pub const WEB_REPLY_JSON:   u16 = 1203;
    pub const WEB_REPLY_BYTES:  u16 = 1204;
    pub const WEB_BODY_BYTES:   u16 = 1205;
    pub const WEB_CLOSE:        u16 = 1206;
}

#[derive(Debug, Serialize, Deserialize)]
pub struct CompiledProgram {
    pub main: Chunk,
    pub functions: Vec<Chunk>,
    pub string_pool: Vec<String>,
    /// Initial values for module global variables (indexed by LoadGlobal/StoreGlobal idx)
    pub global_var_inits: Vec<GlobalInit>,
    /// The files this program was compiled from, indexed by `SrcPos::file`.
    /// Index 0 is the script itself; a module is added when it is first
    /// compiled, so the name a runtime error reports is the file the failing
    /// line is actually in.
    #[serde(default)]
    pub files: Vec<String>,
}

impl CompiledProgram {
    pub fn new(main: Chunk) -> Self {
        Self {
            main,
            functions: Vec::new(),
            string_pool: Vec::new(),
            global_var_inits: Vec::new(),
            files: Vec::new(),
        }
    }
}
