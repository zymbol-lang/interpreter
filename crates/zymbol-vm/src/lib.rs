//! Register VM executor for Zymbol-Lang
//!
//! Sprint 4: replaces tree-walker for hot paths.
//! Sprint 5C: flat register stack — all frames share one Vec<Value>.
//! Sprint 5D: Value uses Rc<T> for heap payloads → sizeof(Value) = 16 bytes.
//! Sprint 5G: ZyStr tagged-pointer SSO — strings ≤ 7 bytes stored inline.
//! Sprint 6A: fused split+HOF instructions (StrSplitMap/Filter/Reduce/Count).
//! Design goals:
//! - registers[idx] O(1) vs HashMap lookup
//! - Flat value_stack: no per-call heap alloc, better cache locality
//! - mem::replace for Return → O(1) move of String/Array
//! - Rc<T> payloads: 2.5x cheaper memset/memcpy on flat stack

mod zy_str;
pub use zy_str::ZyStr;
mod stdlib_builtins;
pub mod host;

use zymbol_intrinsics as intrinsics;

use std::fmt;
use std::io::Write;
use std::mem;
use std::rc::Rc;
use zymbol_common::{Items, Nest};

use thiserror::Error;
use zymbol_bytecode::{BuildPart, Chunk, CompiledProgram, FuncIdx, InputKind, Instruction, Reg};
use zymbol_common::num;

// ──────────────────────────────────────────────────────────────────────────────
// Numeral-mode helpers (mirrors zymbol-interpreter::numeral_mode)
// ──────────────────────────────────────────────────────────────────────────────

const ASCII_BASE: u32 = 0x0030;

/// Rewrites one **formatted number** into the script identified by `block_base`
/// (mirrors zymbol-interpreter::numeral_mode::map_numeral_number): digits, the
/// decimal separator and the thousands separator all follow the script.
///
/// The argument must be a single number and nothing else — the separators are
/// ordinary punctuation, so running this over composite text would rewrite
/// marks that were never separators. Composite text never reaches here: a list,
/// an interpolation and a concatenation each map their numbers one at a time.
///
/// Takes `s` by value so the ASCII fast-path hands the buffer straight back
/// instead of re-allocating it.
fn map_numeral_number(s: String, block_base: u32) -> String {
    if block_base == ASCII_BASE {
        return s;
    }
    let decimal = zymbol_lexer::digit_blocks::decimal_separator(block_base);
    let thousands = zymbol_lexer::digit_blocks::thousands_separator(block_base);
    s.chars()
        .map(|ch| match ch {
            '0'..='9' => char::from_u32(block_base + (ch as u32 - ASCII_BASE)).unwrap_or(ch),
            '.' => decimal,
            ',' => thousands,
            _ => ch,
        })
        .collect()
}

fn numeral_int(value: i64, base: u32) -> String { map_numeral_number(value.to_string(), base) }
fn numeral_float(value: f64, base: u32) -> String { map_numeral_number(num::float_text(value), base) }
fn numeral_bool(value: bool, base: u32) -> String { format!("#{}", numeral_int(if value { 1 } else { 0 }, base)) }

/// Append `n` to `s` in the active script. In ASCII mode — the default, and the
/// path a `"label" i` concatenation inside a loop takes on every iteration — it
/// formats straight into the existing buffer, with no intermediate String.
#[inline]
fn push_numeral_int(s: &mut String, n: i64, base: u32) {
    use std::fmt::Write as _;
    if base == ASCII_BASE {
        let _ = write!(s, "{}", n);
    } else {
        s.push_str(&numeral_int(n, base));
    }
}

/// `push_numeral_int` for floats.
#[inline]
fn push_numeral_float(s: &mut String, f: f64, base: u32) {
    use std::fmt::Write as _;
    if base == ASCII_BASE {
        let _ = write!(s, "{}", f);
    } else {
        s.push_str(&numeral_float(f, base));
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// Runtime Value
// ──────────────────────────────────────────────────────────────────────────────

/// Runtime value — lives in registers.
/// Sprint 5D: heap payloads wrapped in Rc<T> so sizeof(Value) == 16 bytes.
/// Layout: 8-byte discriminant (padded from 1-byte tag with 11 variants) + 8-byte payload.
#[derive(Debug, Clone)]
pub enum Value {
    Int(i64),
    Float(f64),
    Bool(bool),
    Char(char),
    Unit,
    /// Named function reference (type ##(), display <funct/N>)
    Function(FuncIdx, u8),
    /// Sprint 5G: ZyStr (8 bytes) — inline for ≤ 7 bytes, heap Rc<String> otherwise.
    String(ZyStr),
    Array(Rc<Items<Value>>),
    /// Positional tuple: (v1, v2, v3)
    Tuple(Rc<Items<Value>>),
    /// The dictionary, `#(…)`: keys in insertion order, found by hash (GLB-132).
    NamedTuple(Rc<zymbol_common::Dict<Value>>),
    /// Lambda (with or without captures): function + arity + upvalues (type ##->, display <lambd/N>)
    Closure(FuncIdx, u8, Rc<Items<Value>>),
    /// Error value (error-as-value flow: <~ _err inside :! block)
    /// Inner string is the formatted error: "##Kind(message)"
    Error(ZyStr),
}

/// Releasing a collection never recurses (GLB-154): see `zymbol_common::nest`.
impl Nest for Value {
    #[inline]
    fn owns_nest(&self) -> bool {
        match self {
            Value::Array(rc) | Value::Tuple(rc) | Value::Closure(_, _, rc) => Rc::strong_count(rc) == 1 && Rc::weak_count(rc) == 0,
            Value::NamedTuple(rc) => Rc::strong_count(rc) == 1 && Rc::weak_count(rc) == 0,
            _ => false,
        }
    }

    fn take_nested(&mut self, pending: &mut Vec<Value>) {
        match self {
            Value::Array(rc) | Value::Tuple(rc) | Value::Closure(_, _, rc) => {
                if let Some(items) = Rc::get_mut(rc) {
                    items.drain_nested_into(pending);
                }
            }
            Value::NamedTuple(rc) => {
                if let Some(fields) = Rc::get_mut(rc) {
                    fields.drain_nested_into(pending);
                }
            }
            _ => {}
        }
    }
}

/// Materialize a module-level initializer into a runtime value.
///
/// Split out of `Vm::run` because the collection variants are recursive: a
/// dictionary of dictionaries is one initializer and has to be built depth
/// first. It runs once per global at startup, never inside the dispatch loop.
fn global_init_value(init: &zymbol_bytecode::GlobalInit) -> Value {
    use zymbol_bytecode::GlobalInit as G;
    match init {
        G::Int(n) => Value::Int(*n),
        G::Float(f) => Value::Float(*f),
        G::Bool(b) => Value::Bool(*b),
        G::Char(c) => Value::Char(*c),
        G::Str(s) => Value::String(ZyStr::new(s.clone())),
        G::Unit => Value::Unit,
        G::Array(items) => Value::Array(Rc::new(items.iter().map(global_init_value).collect())),
        G::Tuple(items) => Value::Tuple(Rc::new(items.iter().map(global_init_value).collect())),
        G::Dict(fields) => Value::NamedTuple(Rc::new(
            fields.iter().map(|(k, v)| (k.clone(), global_init_value(v))).collect(),
        )),
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Int(n) => write!(f, "{}", n),
            Value::Float(n) => f.write_str(&num::float_text(*n)),
            Value::String(s) => write!(f, "{}", s.as_ref()),
            Value::Char(c) => write!(f, "{}", c),
            Value::Bool(b) => write!(f, "{}", if *b { "#1" } else { "#0" }),
            Value::Array(arr) => {
                write!(f, "[")?;
                for (i, v) in arr.as_ref().iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{}", v)?;
                }
                write!(f, "]")
            }
            Value::Tuple(items) => {
                write!(f, "(")?;
                for (i, v) in items.as_ref().iter().enumerate() {
                    if i > 0 { write!(f, ", ")?; }
                    write!(f, "{}", v)?;
                }
                write!(f, ")")
            }
            Value::NamedTuple(fields) => {
                // `#(…)` — see the note on the tree-walker's `to_display_string_in`.
                write!(f, "#(")?;
                for (i, (name, val)) in fields.as_ref().iter().enumerate() {
                    if i > 0 { write!(f, ", ")?; }
                    write!(f, "{}: {}", name, val)?;
                }
                write!(f, ")")
            }
            Value::Function(_, arity) => write!(f, "<funct/{}>", arity),
            Value::Closure(_, arity, _) => write!(f, "<lambd/{}>", arity),
            Value::Unit => write!(f, "()"),
            Value::Error(s) => write!(f, "{}", s.as_ref()),
        }
    }
}

impl Value {
    /// Whether dropping this value frees anything. The scalars are listed, not
    /// the owners, so a variant added later is dropped until someone says not.
    #[inline]
    fn owns_memory(&self) -> bool {
        !matches!(
            self,
            Value::Int(_) | Value::Float(_) | Value::Bool(_) | Value::Char(_)
                | Value::Unit | Value::Function(..)
        )
    }

    /// Readable type name for diagnostics. Mirrors `zymbol-interpreter`'s
    /// `type_word` and (until it was retired) zyml's `type_name`, so a message naming a type reads the
    /// same whichever engine produced it.
    fn type_word(&self) -> &'static str {
        match self {
            Value::Int(_)        => "integer",
            Value::Float(_)      => "float",
            Value::Bool(_)       => "bool",
            Value::String(_)     => "string",
            Value::Char(_)       => "char",
            Value::Array(_)      => "array",
            Value::Tuple(_) | Value::NamedTuple(_) => "tuple",
            Value::Function(..)  => "function",
            Value::Closure(..)   => "lambda",
            Value::Error(_)      => "error",
            Value::Unit          => "unit",
        }
    }

    #[inline(always)]
    fn is_truthy(&self) -> bool {
        match self {
            Value::Bool(b) => *b,
            Value::Int(n) => *n != 0,
            Value::Unit => false,
            _ => true,
        }
    }

    fn to_string_repr(&self) -> String {
        match self {
            Value::String(s) => s.to_string(),
            // A standalone Unit is nothing, and only INSIDE a collection is it
            // `()` — `[1, , 3]` reads like a typo. `Display` renders the nested
            // form, so this arm is what tells the two apart.
            //
            // Without it, `"" u` built `"()"` in this engine and `""` in the
            // other two: a program composing a message with a NULL column
            // printed something different depending on which one ran it.
            Value::Unit => String::new(),
            other => other.to_string(),
        }
    }

    /// `to_string_repr` with every digit rendered in the numeral system
    /// identified by `block_base` — collection elements included, since a
    /// number does not stop being a number by sitting in a list.
    ///
    /// Mirrors `Value::to_display_string_in` in the tree-walker; the two must
    /// agree character for character.
    fn to_display_in(&self, block_base: u32) -> String {
        // Standalone Unit is nothing; nested Unit is `()`. Mirrors
        // `to_display_string_in` in the tree-walker, which spells the rule the
        // same way and for the same reason.
        fn nested(v: &Value, block_base: u32) -> String {
            match v {
                Value::Unit => "()".to_string(),
                other => other.to_display_in(block_base),
            }
        }
        match self {
            Value::Unit     => String::new(),
            Value::Int(n)   => numeral_int(*n, block_base),
            Value::Float(f) => numeral_float(*f, block_base),
            Value::Bool(b)  => numeral_bool(*b, block_base),
            Value::String(s) => s.to_string(),
            Value::Array(arr) => {
                let contents: Vec<String> =
                    arr.iter().map(|v| nested(v, block_base)).collect();
                format!("[{}]", contents.join(", "))
            }
            Value::Tuple(items) => {
                let contents: Vec<String> =
                    items.iter().map(|v| nested(v, block_base)).collect();
                format!("({})", contents.join(", "))
            }
            Value::NamedTuple(fields) => {
                // `#(…)` — see the note on the tree-walker's `to_display_string_in`.
                let contents: Vec<String> = fields
                    .iter()
                    .map(|(name, v)| format!("{}: {}", name, nested(v, block_base)))
                    .collect();
                format!("#({})", contents.join(", "))
            }
            other => other.to_string(),
        }
    }

    fn type_name(&self) -> &'static str {
        match self {
            Value::Int(_)           => "Int",
            Value::Float(_)         => "Float",
            Value::String(_)        => "String",
            Value::Char(_)          => "Char",
            Value::Bool(_)          => "Bool",
            Value::Array(_)         => "Array",
            Value::Tuple(_)         => "Tuple",
            Value::NamedTuple(_)    => "Dict",
            Value::Function(_, _)   => "Function",
            Value::Closure(_, _, _) => "Function",
            Value::Unit             => "Unit",
            Value::Error(_)         => "Error",
        }
    }

    /// The type as a diagnostic names it, the way the analyzer does: `Int`,
    /// `[Int]`, `(Int, String)`, `#(k: Int)`, `Function`
    /// (`zymbol_common::typeword`, decided 2026-09-16). The tree-walker's
    /// `Value::type_label`, over this engine's values: a message says what kind
    /// of value arrived, and both engines name it with one table.
    pub fn type_label(&self) -> String {
        use zymbol_common::typeword as tw;
        match self {
            Value::Int(_) => tw::INT.to_string(),
            Value::Float(_) => tw::FLOAT.to_string(),
            Value::String(_) => tw::STRING.to_string(),
            Value::Char(_) => tw::CHAR.to_string(),
            Value::Bool(_) => tw::BOOL.to_string(),
            Value::Unit => tw::UNIT.to_string(),
            Value::Error(_) => tw::ERROR.to_string(),
            Value::Function(_, _) | Value::Closure(_, _, _) => tw::FUNCTION.to_string(),
            Value::Array(items) => tw::array(items.iter().map(Value::type_label)),
            Value::Tuple(items) => tw::tuple(items.iter().map(Value::type_label)),
            Value::NamedTuple(fields) => {
                tw::dict(fields.iter().map(|(k, v)| (k.as_str(), v.type_label())))
            }
        }
    }

    /// Returns the Zymbol symbolic type name used in stdlib error messages.
    pub fn zymbol_type_name(&self) -> &'static str {
        match self {
            Value::Int(_)           => "###",
            Value::Float(_)         => "##.",
            Value::String(_)        => "##\"",
            Value::Char(_)          => "##'",
            Value::Bool(_)          => "##?",
            Value::Array(_)         => "##[]",
            Value::Tuple(_)         => "##()",
            Value::NamedTuple(_)    => "##(name:)",
            Value::Function(_, _)   => "##fn",
            Value::Closure(_, _, _) => "##fn",
            Value::Unit             => "##_",
            Value::Error(_)         => "##!",
        }
    }

    /// The type name spelled as the tree-walker's `value_type_name` spells it.
    ///
    /// Destructuring errors are compared verbatim across engines by `zyq consensus`, so the
    /// two must agree to the character — which is why the spellings come from
    /// `zymbol_common::typesym` rather than from a table written out here. This is the
    /// BASE symbol: an array is `##]` whatever it holds, because a failed destructuring is
    /// about the shape and not about the mix. `#?` refines it; see `refined_type_symbol`.
    ///
    /// `zymbol_type_name` above uses a different spelling for the same types (`##[]`
    /// against `##]`, `##()` against `##)`) and cannot be reused here.
    fn tw_type_name(&self) -> &'static str {
        use zymbol_common::typesym as ts;
        match self {
            Value::Int(_)           => ts::INT,
            Value::Float(_)         => ts::FLOAT,
            Value::String(_)        => ts::STRING,
            Value::Char(_)          => ts::CHAR,
            Value::Bool(_)          => ts::BOOL,
            Value::Array(_)         => ts::ARRAY,
            Value::Tuple(_)         => ts::TUPLE,
            Value::NamedTuple(_)    => ts::DICT,
            Value::Function(_, _)   => ts::FUNCTION,
            Value::Closure(_, _, _) => ts::LAMBDA,
            Value::Unit             => ts::UNIT,
            Value::Error(_)         => "##!",
        }
    }

    /// `tw_type_name`, except that an ERROR names its own kind — `##Index`, not the
    /// generic `##!` — exactly as the tree-walker's `base_type_symbol` does.
    ///
    /// The kind is the prefix before `(` of the error's own text, which is where
    /// `Instruction::TypeOf` already read it from to answer `#?`. Written once because
    /// it had been written once and MISSED once: `#?` said `##Index` while a diagnostic
    /// naming the same value said `##!`.
    fn tw_type_name_owned(&self) -> String {
        match self {
            Value::Error(s) => {
                let t = s.as_ref();
                t.find('(').map(|i| &t[..i]).unwrap_or(t).to_string()
            }
            other => other.tw_type_name().to_string(),
        }
    }

    /// The message inside an error's `##Kind(…)` text, which is what `#?` counts.
    ///
    /// The tree-walker keeps kind and message in separate fields and answers
    /// `err.message.len()` (`data_ops.rs`); this engine keeps one string, so the message
    /// is what sits between the first `(` and the final `)`. Answering 0 made the same
    /// value report a length of 57 under one engine and 0 under the other.
    fn error_message_len(&self) -> i64 {
        match self {
            Value::Error(s) => {
                let t = s.as_ref();
                match (t.find('('), t.strip_suffix(')')) {
                    // Code points, like `$#` and like `#?` on a String.
                    (Some(i), Some(no_paren)) => no_paren[i + 1..].chars().count() as i64,
                    _ => t.chars().count() as i64,
                }
            }
            _ => 0,
        }
    }

    /// What `#?` answers: `tw_type_name`, except that an array whose elements are not all
    /// one type is a list, `##[`.
    ///
    /// The mix is read from the value NOW, not from how the literal was written: `#[…]`
    /// declares a mix to the analyzer and leaves no trace on the value, so a heterogeneous
    /// array out of `json::decode` answers `##[` with no mark anywhere, and
    /// `#[1, "dos"]$-[2]` answers `##]` because a single Int is not a mix.
    fn refined_type_symbol(&self) -> &'static str {
        match self {
            Value::Array(items) => {
                zymbol_common::typesym::array_symbol(items.iter().map(Value::tw_type_name))
            }
            other => other.tw_type_name(),
        }
    }

    /// The `(symbol, count)` pair `#?` builds its tuple from. Written once because it had
    /// been written twice — the two dispatch paths below each carried their own copy, and
    /// a table kept in two places is a table that eventually disagrees with itself.
    fn type_metadata(&self) -> (&'static str, i64) {
        let count = match self {
            Value::Int(n) => n.to_string().len() as i64,
            Value::Float(fl) => num::float_text(*fl).len() as i64,
            Value::String(s) => s.char_len() as i64,
            Value::Char(_) | Value::Bool(_) => 1,
            Value::Array(a) => a.as_ref().len() as i64,
            Value::Tuple(t) => t.as_ref().len() as i64,
            Value::NamedTuple(f) => f.as_ref().len() as i64,
            Value::Function(_, arity) => *arity as i64,
            Value::Closure(_, arity, _) => *arity as i64,
            _ => 0,
        };
        let symbol = match self {
            Value::Unit | Value::Error(_) => zymbol_common::typesym::UNIT,
            other => other.refined_type_symbol(),
        };
        (symbol, count)
    }

    /// Equality for pattern matching and $? operator
    fn equals(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::Int(a), Value::Int(b)) => a == b,
            (Value::Float(a), Value::Float(b)) => a == b,
            // Int/Float promotion, to match the ordering comparisons and the
            // tree-walker. See zymbol-interpreter::values_equal_static.
            (Value::Int(a), Value::Float(b)) | (Value::Float(b), Value::Int(a)) => num::cmp_int_float(*a, *b) == Some(std::cmp::Ordering::Equal),
            (Value::String(a), Value::String(b)) => a.as_ref() == b.as_ref(),
            (Value::Char(a), Value::Char(b)) => a == b,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Unit, Value::Unit) => true,
            // Two functions are equal when they are THE SAME function
            // (BUG-ZYB-012). A named one is its index in the function table,
            // which is stable however many names point at it; a closure is its
            // index AND the upvalues it captured, because the same lambda
            // evaluated twice — next time round a loop — is two closures.
            //
            // Same shape as the missing `Array` arm above: no arm meant
            // `_ => false`, so a function never equalled itself, while the
            // browser engine said `#1` to any two functions at all. Neither had
            // been decided; identity is what was.
            (Value::Function(ia, aa), Value::Function(ib, ab)) => ia == ib && aa == ab,
            (Value::Closure(ia, aa, ua), Value::Closure(ib, ab, ub)) => {
                ia == ib && aa == ab && Rc::ptr_eq(ua, ub)
            }
            (Value::Tuple(a), Value::Tuple(b)) => {
                a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| x.equals(y))
            }
            // Arrays compare element by element, exactly as tuples do. The
            // missing arm fell through to `_ => false`, so `[1,2,3] == [1,2,3]`
            // answered #0 in the VM and #1 in the other two engines (DM-02): a
            // silent wrong answer, and a `?` on it took the opposite branch.
            //
            // Recursing through `equals` is what gives nested arrays and the
            // Int/Float promotion for free — element equality has to be the same
            // relation as scalar equality, or `[1] == [1.0]` disagrees with
            // `1 == 1.0`, which is #1 and documented.
            (Value::Array(a), Value::Array(b)) => {
                a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| x.equals(y))
            }
            // Two dictionaries are equal when they hold the same keys with the
            // same values — decided 2026-08-19 (DM-22). Both Rust engines said
            // `#0`, which was indefensible: every other collection compares by
            // value, and a dictionary that never equals another cannot be
            // tested, deduplicated or asserted on.
            //
            // Key ORDER is not part of it. Insertion order is preserved for
            // walking, as in Python's dict, but two dictionaries built in a
            // different order still hold the same thing.
            (Value::NamedTuple(a), Value::NamedTuple(b)) => {
                a.len() == b.len()
                    && a.iter().all(|(ka, va)| b.get(ka).is_some_and(|vb| va.equals(vb)))
            }
            _ => false,
        }
    }

}

// ──────────────────────────────────────────────────────────────────────────────
// FrameInfo — Sprint 5C: metadata only, no registers
// Sprint 5E: slim FrameInfo — heap-allocate rare fields to reduce sizeof
// ──────────────────────────────────────────────────────────────────────────────

/// An error that reached a handler and has not been dealt with yet (GLB-010).
///
/// It stays pending through the clauses of its `!?` until one handles it, and
/// through the `:>` after them; whatever is still pending when the `!?` ends is
/// raised again. The original error is kept, not its printed form, so it leaves
/// with its own kind and — through `origin_*` — from the line that raised it.
struct Pending {
    /// The register of the `!?` that caught it (`TryLand`), which is also how
    /// `TryHandled` and `TryRethrow` recognise it as theirs.
    tag: Reg,
    err: VmError,
    kind: &'static str,
    origin_ip: u32,
    origin_chunk: u32,
}

/// Error state of a frame — allocated the first time an error lands in it.
#[derive(Default)]
struct FrameError {
    pending: Vec<Pending>,
}

/// Frame metadata — registers live in value_stack[base..next_base]
/// sizeof target: ~40 bytes (down from 88)
struct FrameInfo {
    /// Offset in value_stack where this frame's registers start
    base: u32,
    /// Saved IP of the caller (valid when this frame is not the top)
    ip: u32,
    /// chunk_idx: u32::MAX = main chunk, else index into program.functions
    chunk_idx: u32,
    /// Register in the caller frame where the return value should be written
    return_reg: u16,
    /// The armed handler: where an error raised in this frame goes
    /// (u32::MAX = none). The one it replaced lives in a register of the `!?`
    /// that armed it (`TryBegin`), so nesting costs no allocation.
    catch_ip: u32,
    /// Pending errors — allocated only when an error lands in this frame
    error: Option<Box<FrameError>>,
    /// Output param writeback — None for most functions (saves 24 bytes)
    // Box is intentional: keeps `Option` at 8 bytes (vs 24 for a bare Vec) in the
    // common None case. The extra allocation only happens on the rare write path.
    #[allow(clippy::box_collection)]
    writeback: Option<Box<Vec<(usize, Reg)>>>,
}

// ──────────────────────────────────────────────────────────────────────────────
// VM Error
// ──────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Error)]
pub enum VmError {
    // Phrased as the LANGUAGE, not as the check that noticed. "type error:
    // expected Int, got String" names an internal predicate; a reader is told
    // what the program did wrong.
    #[error("this needs {expected} and got {got}")]
    TypeError { expected: &'static str, got: String },
    #[error("division by zero")]
    DivisionByZero,
    #[error("modulo by zero")]
    ModuloByZero,
    /// An integer result outside `zymbol_common::num`'s range. Spelled exactly
    /// as the tree-walker spells it — `zyq consensus` compares the text.
    #[error("integer overflow: {a} {op} {b}")]
    IntOverflow { a: i64, op: &'static str, b: i64 },
    /// `###`/`##!` on a float with no integer form in range.
    #[error("integer overflow: {op} cannot represent this float")]
    CastOverflow { op: &'static str },
    /// `0x|"…"|` and its siblings reading a code that is no character (GLB-113).
    #[error("character out of range: {prefix}|…| cannot represent this code")]
    CodeOutOfRange { prefix: &'static str },
    /// `container` is spelled as the tree-walker spells it — the read path there
    /// names the thing that was too short, and one message that always said
    /// "array" told a program indexing past the end of a STRING that its array
    /// was short. `zyq consensus` compares the text.
    #[error("{container} index out of bounds: index {index} for {container} of length {length}")]
    IndexOutOfBounds { index: i64, length: usize, container: &'static str },
    #[error("index 0 is invalid — Zymbol uses 1-based indexing (use 1 for the first element, -1 for the last)")]
    IndexZero,
    #[error("undefined function index {0}")]
    UndefinedFunction(FuncIdx),
    #[error("register {0} out of range")]
    RegisterOutOfRange(Reg),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Generic(String),
    /// A type mistake worded as the tree-walker words that operation —
    /// `map requires array, got Int` — and still of the `##Type` family, which
    /// `TypeError`'s generic `this needs X and got Y` was (step 3.5b, decided
    /// 2026-09-16). The type is named with `Value::type_label`.
    #[error("{0}")]
    TypeMsg(String),

    /// A message whose family is `##Index`: the type is right and the VALUE is
    /// not — a count that came out negative, an index below 1. D1 puts those in
    /// `##Index`, and `TypeMsg` was the only message-carrying variant there
    /// was, so they were answering `##Type`.
    #[error("{0}")]
    IndexMsg(String),

    /// A message whose family is `##Parse`: a text that had to be read as a
    /// number and is not one — `"a" < 10` (GLB-094). The message carries the
    /// text, so its words could not be left to decide the family: `"index" < 10`
    /// was an `##Index`.
    #[error("{0}")]
    ParseMsg(String),

    /// A message whose family is `##Range`: a text in a base whose digits name
    /// a number past the integer range (D-25). The message carries the digits.
    #[error("{0}")]
    RangeMsg(String),

    /// A message whose family is `##Key`: a key that is not in the dictionary.
    /// The message carries the key and the keys there are, so their words could
    /// not be left to decide the family: a key called `overflow` was a
    /// `##Range` (GLB-097).
    #[error("{0}")]
    KeyMsg(String),

    /// A message whose family is `##IO`: a subscript that is not there, or that
    /// cannot be run. The message carries the path, and its words chose the
    /// family — `</ index_type.zy />` was an `##Index` (GLB-099).
    #[error("{0}")]
    IoMsg(String),

    /// A message whose family is `##_`, declared rather than read: a name used
    /// after `\`. The message carries the name, and its words chose the family —
    /// a variable called `index` was an `##Index` (GLB-099).
    #[error("{0}")]
    PlainMsg(String),

    /// A runtime error that knows where it happened. Built once, at the edge of
    /// `run`, from the instruction pointer the VM was on — so the hot loop pays
    /// two stores per instruction and nothing more. `Display` is the message
    /// alone, so `!?` catches the same text it always did.
    #[error("{message}")]
    Located { message: String, file: String, line: u32, column: u32 },
}

impl VmError {
    /// Where the error happened, if it knows. Line only — see
    /// `RuntimeError::location` for why there is no column.
    pub fn location(&self) -> Option<(&str, u32)> {
        match self {
            VmError::Located { file, line, .. } => Some((file, *line)),
            _ => None,
        }
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// Free helpers (not methods — avoids borrow conflicts in the dispatch loop)
// ──────────────────────────────────────────────────────────────────────────────

/// Run `cmd` through the system shell, for `<\ \>` and `</ />`.
///
/// Shared by both instructions and resolved by the same code the tree-walker uses
/// (`zymbol_common::shell`), so the two engines cannot disagree about which shell
/// a script runs in. A spawn failure names the program, which the previous
/// `failed to execute bash command: program not found` did not — it named a shell
/// the code was not even running.
/// Whether a value is, or holds anywhere inside it, a function or a lambda.
/// A function has no text a shell could take; the tree-walker refuses it at any
/// depth of the collection it is joined from (GLB-017 A).
fn holds_function(v: &Value) -> bool {
    match v {
        Value::Function(..) | Value::Closure(..) => true,
        Value::Array(items) | Value::Tuple(items) => items.iter().any(holds_function),
        Value::NamedTuple(fields) => fields.iter().any(|(_, v)| holds_function(v)),
        _ => false,
    }
}

/// The text a value becomes inside `<\ … \>`: a collection is its elements
/// joined with spaces, at any depth — shell words, the tree-walker's
/// `value_to_bash_str`. Its display form (`[1, 2]`, `(3, x)`, `#(…)`) is shell
/// syntax or a comment to `sh` (GLB-017 G).
/// The words of a value placed in a command: one for a scalar, one per element of
/// a collection at any depth — not its display, whose `(`, `[` and `#` the shell
/// would read as syntax (G2: each is then quoted).
fn shell_words(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Array(items) | Value::Tuple(items) => items.iter().for_each(|i| shell_words(i, out)),
        Value::NamedTuple(fields) => fields.iter().for_each(|(_, i)| shell_words(i, out)),
        other => out.push(other.to_string_repr()),
    }
}

fn run_in_shell(cmd: &str) -> Result<std::process::Output, VmError> {
    let mut shell =
        zymbol_common::shell::shell_command(cmd).map_err(|e| VmError::Generic(e.to_string()))?;
    zymbol_common::shell::run_command(&mut shell).map_err(|e| {
        VmError::Generic(format!(
            "failed to run `{}`: {}",
            shell.get_program().to_string_lossy(),
            e
        ))
    })
}

/// `1234567` → `1,234,567`.
fn fmt_comma_digits(digits: &str) -> String {
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 { out.push(','); }
        out.push(c);
    }
    out
}

/// The decimal count held in a register, for the `*Dyn` format opcodes.
fn vm_precision_from(v: &Value) -> Result<u32, VmError> {
    match v {
        Value::Int(n) if *n >= 0 => Ok(*n as u32),
        // Worded as the tree-walker words them (step 3.5b).
        Value::Int(n) => Err(VmError::IndexMsg(format!("decimal count must not be negative, got {}", n))),
        other => Err(VmError::TypeMsg(format!(
            "decimal count must be a whole number, got {}", other.type_label()))),
    }
}

/// The number a format opcode operates on. Mirrors the immediate path, which
/// also accepts a string that parses — the tree-walker rejects a non-number and
/// returning 0.0 silently made the two engines disagree.
fn vm_number_from(v: &Value) -> Result<f64, VmError> {
    match v {
        Value::Int(n) => Ok(*n as f64),
        Value::Float(f) => Ok(*f),
        other => ascii_digits(other.to_string().trim())
            .parse::<f64>()
            .map_err(|_| VmError::TypeError {
                expected: "number",
                got: other.type_name().to_string(),
            }),
    }
}

/// The number `#,` and `#^` write: an Int stays an Int, so that its own digits
/// are written and not those of the nearest double. `None` is not a number.
fn vm_written_from(v: &Value) -> Option<num::Num> {
    match v {
        Value::Int(n) => Some(num::Num::Int(*n)),
        Value::Float(f) => Some(num::Num::Float(*f)),
        other => {
            let text = other.to_string();
            let text = ascii_digits(text.trim());
            match text.parse::<i64>() {
                Ok(n) if num::in_int_range(n) => Some(num::Num::Int(n)),
                _ => text.parse::<f64>().ok().map(num::Num::Float),
            }
        }
    }
}

/// Format with thousands separators: prec_kind 0=none, 1=round, 2=truncate
fn vm_fmt_thousands(v: num::Num, prec_kind: u8, prec_n: u32) -> String {
    let num = match v {
        num::Num::Int(n) => return num::thousands_int(n, if prec_kind == 0 { 0 } else { prec_n }),
        num::Num::Float(f) => f,
        num::Num::None => return String::new(),
    };
    let num = match prec_kind {
        1 => num::round_written(num, prec_n),
        2 => num::trunc_written(num, prec_n),
        _ => num,
    };
    let neg = num < 0.0;
    let abs_f = num.abs();
    // Written by the float itself: through an i64, `1e21` came out as i64's top.
    let int_part = abs_f.floor();
    let mut s = fmt_comma_digits(&format!("{int_part}"));
    match prec_kind {
        0 => {
            let full_s = num::float_text(abs_f);
            if let Some(dot_pos) = full_s.find('.') {
                s.push_str(&full_s[dot_pos..]);
            }
        }
        _ => {
            if prec_n > 0 {
                let frac = abs_f - int_part;
                let frac_s = format!("{:.prec$}", frac, prec = prec_n as usize);
                if let Some(dot_pos) = frac_s.find('.') {
                    s.push_str(&frac_s[dot_pos..]);
                }
            }
        }
    }
    if neg { s.insert(0, '-'); }
    s
}

/// Format in scientific notation: prec_kind 0=none, 1=round, 2=truncate
fn vm_fmt_scientific(v: num::Num, prec_kind: u8, prec_n: u32) -> String {
    let num = match v {
        num::Num::Int(n) if prec_kind == 0 => return format!("{n:e}"),
        num::Num::Int(n) => return num::sci_written_int(n, prec_n, prec_kind == 1),
        num::Num::Float(f) => f,
        num::Num::None => return String::new(),
    };
    match prec_kind {
        0 => num::sci_text(num),
        1 => num::sci_written(num, prec_n, true),
        _ => num::sci_written(num, prec_n, false),
    }
}

#[inline(always)]
/// Numeric equality against an integer immediate, promoting Float like every
/// other comparison does. `?? 3.0 { 3 => … }` compiles to CmpEqImm, so without
/// this a Float subject raised a type error in the fast path and silently left
/// the destination register unwritten in the slow one.
fn num_eq_imm(v: &Value, imm: i64) -> Option<bool> {
    match v {
        Value::Int(n) => Some(*n == imm),
        Value::Float(f) => Some(num::cmp_int_float(imm, *f) == Some(std::cmp::Ordering::Equal)),
        _ => None,
    }
}

/// Ordering comparison (`<`, `<=`, `>`, `>=`) — the single rule both engines use.
///
/// Numeric when *both* sides are numbers, where a string counts as a number if
/// `#|…|` would convert it: digits from any of the 69 supported scripts, so
/// `"४२" > "९"` compares 42 against 9 exactly as `"42" > "9"` does. Two
/// non-numeric strings compare lexicographically. A number against a string
/// that is not a number is `None` — the caller raises, matching the
/// tree-walker's `compare_values`.
///
/// Equality (`==`, `!=`) deliberately does NOT go through here: `"5" == 5` is
/// false in both engines and stays false.
fn cmp_order(va: &Value, vb: &Value) -> Option<i32> {
    use std::cmp::Ordering;
    fn ord(o: Ordering) -> i32 { match o { Ordering::Less => -1, Ordering::Equal => 0, Ordering::Greater => 1 } }
    fn as_int(s: &str) -> Option<i64> {
        match num::parse(&ascii_digits(s.trim())) { num::Num::Int(n) => Some(n), _ => None }
    }
    fn as_f64(s: &str) -> Option<f64> { ascii_digits(s.trim()).parse::<f64>().ok() }
    // NaN has no ordering against anything, itself included. Folding that into
    // `Equal` made `nan <= 1.0` and `nan >= 1.0` both true.
    fn f_ord(x: f64, y: f64) -> i32 { x.partial_cmp(&y).map_or(INCOMPARABLE, ord) }
    // An Int against a Float, exactly (D-16): `as f64` rounds above 2⁵³.
    fn if_ord(x: i64, y: f64) -> i32 { num::cmp_int_float(x, y).map_or(INCOMPARABLE, ord) }
    fn fi_ord(x: f64, y: i64) -> i32 { num::cmp_int_float(y, x).map_or(INCOMPARABLE, |o| ord(o.reverse())) }

    match (va, vb) {
        (Value::Int(x), Value::Int(y))     => Some(ord(x.cmp(y))),
        (Value::Float(x), Value::Float(y)) => Some(f_ord(*x, *y)),
        (Value::Int(x), Value::Float(y))   => Some(if_ord(*x, *y)),
        (Value::Float(x), Value::Int(y))   => Some(fi_ord(*x, *y)),
        (Value::Char(x), Value::Char(y))   => Some(ord(x.cmp(y))),
        (Value::Bool(x), Value::Bool(y))   => Some(ord(x.cmp(y))),
        (Value::String(x), Value::String(y)) => {
            match (as_int(x.as_str()), as_int(y.as_str())) {
                (Some(a), Some(b)) => Some(ord(a.cmp(&b))),
                (Some(a), None) if as_f64(y.as_str()).is_some() => as_f64(y.as_str()).map(|f| if_ord(a, f)),
                (None, Some(b)) if as_f64(x.as_str()).is_some() => as_f64(x.as_str()).map(|f| fi_ord(f, b)),
                _ => match (as_f64(x.as_str()), as_f64(y.as_str())) {
                    (Some(a), Some(b)) => Some(f_ord(a, b)),
                    _ => Some(ord(x.as_str().cmp(y.as_str()))),
                },
            }
        }
        (Value::String(s), Value::Int(i)) => match as_int(s.as_str()) {
            Some(n) => Some(ord(n.cmp(i))),
            None => as_f64(s.as_str()).map(|f| fi_ord(f, *i)),
        },
        (Value::Int(i), Value::String(s)) => match as_int(s.as_str()) {
            Some(n) => Some(ord(i.cmp(&n))),
            None => as_f64(s.as_str()).map(|f| if_ord(*i, f)),
        },
        (Value::String(s), Value::Float(f)) => match as_int(s.as_str()) {
            Some(n) => Some(if_ord(n, *f)),
            None => as_f64(s.as_str()).map(|n| f_ord(n, *f)),
        },
        (Value::Float(f), Value::String(s)) => match as_int(s.as_str()) {
            Some(n) => Some(fi_ord(*f, n)),
            None => as_f64(s.as_str()).map(|n| f_ord(*f, n)),
        },
        // ZYVM-001: a tuple used to compare element by element here, so
        // `(1, 2) < (3, 4)` answered `#1` under the VM and was refused by the
        // tree-walker. The tuple is positional and heterogeneous — `(1, "a") <
        // (2, #0)` has no defensible answer — so the language has no ordering
        // for it, and the two engines now say so with one message. Equality is
        // untouched: `==` does not go through here, and two tuples still
        // compare equal element by element.
        _ => None,
    }
}

/// The tree-walker's refusal for an ordering comparison it will not make, so
/// both engines fail with the same text — and the same kind: two types that
/// never compare are a `##Type` (D1; GLB-091). A string against a number is
/// decided by the text's VALUE (`"5" < 10` compares); when the text is not a
/// number, reading it as one is what failed, and that is a `##Parse` (GLB-094).
fn cmp_order_error(va: &Value, vb: &Value, op: &str) -> VmError {
    match (va, vb) {
        (Value::String(s), Value::Int(i)) => VmError::ParseMsg(
            format!("cannot compare string '{}' with integer {} using operator '{}'", s.as_ref(), i, op)),
        (Value::Int(i), Value::String(s)) => VmError::ParseMsg(
            format!("cannot compare integer {} with string '{}' using operator '{}'", i, s.as_ref(), op)),
        (Value::String(s), Value::Float(f)) => VmError::ParseMsg(
            format!("cannot compare string '{}' with float {} using operator '{}'", s.as_ref(), f, op)),
        (Value::Float(f), Value::String(s)) => VmError::ParseMsg(
            format!("cannot compare float {} with string '{}' using operator '{}'", f, s.as_ref(), op)),
        (a, b) => VmError::TypeMsg(
            format!("cannot compare values with operator '{}': {} and {}", op, a.type_name(), b.type_name())),
    }
}

/// The refusal of `##.`, `###` and `##!` for an operand that is not a number,
/// in the tree-walker's words: a String gets the way to read it as one,
/// `#|text|`, which was not found from the casts' error (GAP-ZYE-008).
fn numeric_cast_refusal(op: &str, type_name: &str) -> String {
    let help = if type_name == "String" { zymbol_common::TEXT_AS_NUMBER_HELP } else { "" };
    format!("{op} requires a numeric value, got {type_name}{help}")
}

/// The tree-walker's refusal for an arithmetic operation whose operands are not
/// numbers — **spelled per operator** (ZYVM-002).
///
/// It used to be one string, `+ is arithmetic only …`, reached from every
/// arithmetic instruction through one shared macro. So `7 - "a"` was refused
/// with guidance about an operator the program had not written, and `'a' + 'b'`
/// — where that guidance is exactly right — got the generic "this needs a
/// number" instead, because it took a different path. The message was tied to
/// the code route, not to the operator; now it is tied to the operator.
///
/// The guidance for `+` and for `/` is for text on either side; with no text in
/// sight they name the types like every other operator (GLB-059, GLB-090,
/// decided 2026-10-05).
/// The kind is `##Type` at every raise site (`VmError::TypeMsg`, GLB-088).
fn arith_type_error(op: &str, a: &Value, b: &Value) -> String {
    let text = matches!(a, Value::String(_)) || matches!(b, Value::String(_));
    match op {
        // Text beside a number may also have meant reading the text as one
        // — `"12" + 1` — and that way is named too (GAP-ZYE-008).
        "+" if text => {
            let number = matches!(a, Value::Int(_) | Value::Float(_)) || matches!(b, Value::Int(_) | Value::Float(_));
            let help = if number { zymbol_common::TEXT_AS_NUMBER_HELP } else { "" };
            format!("+ is arithmetic only — use juxtaposition to concatenate strings: \"a\" b \"c\"{help}")
        }
        "/" if text => "/ requires numeric operands — use $/ to split strings".to_string(),
        "/!" if matches!((a, b), (Value::Int(_) | Value::Float(_), Value::Int(_) | Value::Float(_))) =>
            num::int_div_refusal(a.type_name(), b.type_name()),
        "^" => format!("power operator requires numeric operands: {}, {}", a.type_name(), b.type_name()),
        _   => format!("arithmetic requires numeric operands: {}, {}", a.type_name(), b.type_name()),
    }
}

/// The tree-walker's refusal for `&&` / `||` on an operand that is not a Bool.
///
/// ZYVM-001: the VM read both operands through `is_truthy()`, so `7 && 3`
/// answered `#1` where the tree-walker refused — and the semantic analyser,
/// which both engines share, had already emitted the warning in both. The
/// language settled this for the loop specifier in v0.0.9 — there is no
/// truthiness; a thing is what it is or it is refused — and the logical
/// operators follow the same rule.
fn logical_type_error(op: &str, v: &Value) -> String {
    format!("logical {} requires boolean operands, got {}", op, v.type_name())
}

/// Returned by `cmp_direct` and `cmp_order` for values with no ordering at all
/// — two different types, or anything involving NaN.
///
/// It is deliberately not a value the sign tests would accept: an ordering
/// comparison against it must be *false in all four directions*, which is what
/// IEEE-754 says about NaN. That is why the operators below ask `ord_lt(r)`
/// rather than `r < 0` — `INCOMPARABLE > 0` is true, and reading the sign is
/// exactly the bug this constant exists to prevent.
const INCOMPARABLE: i32 = 2;

#[inline] fn ord_lt(r: i32) -> bool { r == -1 }
#[inline] fn ord_le(r: i32) -> bool { r == -1 || r == 0 }
#[inline] fn ord_gt(r: i32) -> bool { r == 1 }
#[inline] fn ord_ge(r: i32) -> bool { r == 1 || r == 0 }

fn cmp_direct(va: &Value, vb: &Value) -> i32 {
    use std::cmp::Ordering;
    fn ord(o: Ordering) -> i32 { match o { Ordering::Less => -1, Ordering::Equal => 0, Ordering::Greater => 1 } }
    match (va, vb) {
        (Value::Int(x), Value::Int(y))     => ord(x.cmp(y)),
        // `unwrap_or(Equal)` here made NaN equal to every float, including
        // itself: `partial_cmp` returns None precisely when one side is NaN, and
        // callers read 0 as "equal". INCOMPARABLE is a non-zero code, so `==` is
        // false and `!=` is true — which is what IEEE-754 says about NaN, and
        // what the other three engines already did.
        (Value::Float(x), Value::Float(y)) => x.partial_cmp(y).map_or(INCOMPARABLE, ord),
        (Value::Int(x), Value::Float(y))   => num::cmp_int_float(*x, *y).map_or(INCOMPARABLE, ord),
        (Value::Float(x), Value::Int(y))   => num::cmp_int_float(*y, *x).map_or(INCOMPARABLE, |o| ord(o.reverse())),
        (Value::String(x), Value::String(y)) => ord(x.as_str().cmp(y.as_str())),
        (Value::Char(x), Value::Char(y))   => ord(x.cmp(y)),
        (Value::Bool(x), Value::Bool(y))   => ord(x.cmp(y)),
        // Unit is equal to Unit. There is one Unit value, so this is both the
        // type test and the value test, and `##_ == ##_` had better be `#1` now
        // that `##_` can be written (GAP-ZYB-009).
        //
        // Missing here, this VM said a Unit was not equal to ITSELF while the
        // other two engines said it was — the fourth arm to go missing from a
        // comparison in this file, after `Array` (DM-02), `NamedTuple` (DM-22)
        // and `Function` (BUG-ZYB-012). `Value::equals` had it; this does not
        // share code with it, and that is the whole defect.
        (Value::Unit, Value::Unit)         => 0,
        (Value::Tuple(x), Value::Tuple(y)) => {
            if x.len() != y.len() { return 1; }
            for (a, b) in x.iter().zip(y.iter()) {
                let r = cmp_direct(a, b);
                if r != 0 { return r; }
            }
            0
        }
        // Same arm for arrays, and for the same reason as in `Value::equals`
        // above: without it `[1,2,3] == [1,2,3]` was #0 in the VM alone (DM-02).
        //
        // This function returns an ordering code and `==` reads 0 as equal, so a
        // non-zero result also makes `<>` true — which is all `==`/`<>` need. It
        // is not an order on arrays: no engine defines one, and the first
        // differing element's code is returned only so equality is decided.
        (Value::Array(x), Value::Array(y)) => {
            if x.len() != y.len() { return 1; }
            for (a, b) in x.iter().zip(y.iter()) {
                let r = cmp_direct(a, b);
                if r != 0 { return r; }
            }
            0
        }
        // Two dictionaries are equal when they hold the same keys with the same
        // values (DM-22, decided 2026-08-19). Key ORDER is not part of it: two
        // dictionaries built in a different order still hold the same thing, so
        // this looks each key up rather than zipping.
        (Value::NamedTuple(x), Value::NamedTuple(y)) => {
            if x.len() != y.len() { return 1; }
            for (ka, va) in x.iter() {
                match y.get(ka) {
                    Some(vb) if cmp_direct(va, vb) == 0 => {}
                    _ => return 1,
                }
            }
            0
        }
        // Two functions are equal when they are THE SAME function (BUG-ZYB-012)
        // — see `Value::equals`, which this has to agree with, because the two
        // dispatch loops of this VM reach equality through different doors:
        // one calls `equals` and the other calls this.
        //
        // There is no ORDER on functions and none is implied: `1` only means
        // "not equal", which is what `==` and `<>` read.
        (Value::Function(ia, aa), Value::Function(ib, ab)) => {
            if ia == ib && aa == ab { 0 } else { 1 }
        }
        (Value::Closure(ia, aa, ua), Value::Closure(ib, ab, ub)) => {
            if ia == ib && aa == ab && Rc::ptr_eq(ua, ub) { 0 } else { 1 }
        }
        _ => 1,
    }
}

/// Human-readable description of what an `InputKind` expects (for re-prompt hints and
/// the EOF error). Kept in sync with the tree-walker's `describe_input_cast`.
fn vm_describe_input_kind(kind: &InputKind) -> String {
    match kind {
        InputKind::Raw | InputKind::Text { max: None } => "text".to_string(),
        InputKind::Numeric | InputKind::Float => "a number".to_string(),
        InputKind::Decimal { total, decimals } => format!(
            "a number with up to {} digits and {} decimals", total, decimals
        ),
        InputKind::Int { max_digits: Some(n) } => format!("an integer of up to {} digits", n),
        InputKind::Int { max_digits: None } => "an integer".to_string(),
        InputKind::Text { max: Some(n) } => format!("text of up to {} characters", n),
        InputKind::Char => "a single character".to_string(),
    }
}

/// Validate a trimmed input line against an `InputKind`, producing the typed VM value
/// or `Err(hint)`. Mirrors the tree-walker's `validate_input` so both engines agree.
fn vm_validate_input(s: &str, kind: &InputKind) -> Result<Value, String> {
    match kind {
        InputKind::Raw => Ok(Value::String(ZyStr::new(s.to_string()))),
        InputKind::Numeric => {
            match num::parse(s) {
                num::Num::Int(i) => Ok(Value::Int(i)),
                num::Num::Float(f) => Ok(Value::Float(f)),
                num::Num::None => match normalize_unicode_digits(s).map(|n| num::parse(&n)) {
                    Some(num::Num::Int(i)) => Ok(Value::Int(i)),
                    Some(num::Num::Float(f)) => Ok(Value::Float(f)),
                    _ => Ok(Value::String(ZyStr::new(s.to_string()))),
                },
            }
        }
        InputKind::Float => ascii_digits(s).parse::<f64>()
            .map(Value::Float)
            .map_err(|_| vm_describe_input_kind(kind)),
        InputKind::Decimal { total, decimals } => vm_validate_decimal(&ascii_digits(s), *total, *decimals)
            .map(Value::Float)
            .ok_or_else(|| vm_describe_input_kind(kind)),
        InputKind::Int { max_digits } => vm_validate_int(&ascii_digits(s), *max_digits)
            .map(Value::Int)
            .ok_or_else(|| vm_describe_input_kind(kind)),
        InputKind::Text { max } => {
            let too_long = matches!(max, Some(n) if s.chars().count() > *n as usize);
            if too_long { Err(vm_describe_input_kind(kind)) }
            else { Ok(Value::String(ZyStr::new(s.to_string()))) }
        }
        InputKind::Char => {
            let mut it = s.chars();
            match (it.next(), it.next()) {
                (Some(c), None) => Ok(Value::Char(c)),
                _ => Err(vm_describe_input_kind(kind)),
            }
        }
    }
}

/// Parse `s` as an integer with at most `max_digits` digits (ignoring a leading sign).
fn vm_validate_int(s: &str, max_digits: Option<u32>) -> Option<i64> {
    let n: i64 = s.parse().ok()?;
    if let Some(maxd) = max_digits {
        if s.chars().filter(|c| c.is_ascii_digit()).count() > maxd as usize {
            return None;
        }
    }
    Some(n)
}

/// Parse `s` as a fixed-format decimal (optional sign, digits, at most one `.`,
/// at most `decimals` fractional and `total` overall digits; no scientific notation).
fn vm_validate_decimal(s: &str, total: u32, decimals: u32) -> Option<f64> {
    let value: f64 = s.parse().ok()?;
    let body = s.strip_prefix(['+', '-']).unwrap_or(s);
    let mut int_digits = 0u32;
    let mut frac_digits = 0u32;
    let mut seen_dot = false;
    for c in body.chars() {
        if c == '.' {
            if seen_dot { return None; }
            seen_dot = true;
        } else if c.is_ascii_digit() {
            if seen_dot { frac_digits += 1; } else { int_digits += 1; }
        } else {
            return None;
        }
    }
    if frac_digits > decimals || int_digits + frac_digits > total {
        return None;
    }
    Some(value)
}

/// The ASCII form of a numeric string written in any of the 69 supported digit
/// scripts (mirrors `zymbol_interpreter::data_ops::ascii_digits`): every numeric
/// cast normalizes through this, so a number the program rendered under an
/// active numeral mode parses back exactly like its ASCII twin.
fn ascii_digits(s: &str) -> std::borrow::Cow<'_, str> {
    if s.is_ascii() {
        return std::borrow::Cow::Borrowed(s);
    }
    match normalize_unicode_digits(s) {
        Some(normalized) => std::borrow::Cow::Owned(normalized),
        None => std::borrow::Cow::Borrowed(s),
    }
}

// The one normalizer, shared with the tree-walker and with the lexer's own
// literal scanner — see `zymbol_lexer::digit_blocks::ascii_number`.
use zymbol_lexer::digit_blocks::ascii_number as normalize_unicode_digits;

#[inline(always)]
/// The `##` family of a VM error.
///
/// A variant that says what went wrong decides it; everything else is read from
/// the message by the rule the tree-walker uses (`zymbol_common::errkind`), so a
/// native's `incompatible argument type(s)` is a ##Type in both engines — it was
/// a ##_ here, and `:! ##Type` could not meet it (GLB-010).
fn vm_error_kind(e: &VmError) -> &'static str {
    match e {
        VmError::TypeError { .. } | VmError::TypeMsg(_) => "Type",
        VmError::DivisionByZero | VmError::ModuloByZero => "Div",
        VmError::IntOverflow { .. } | VmError::CastOverflow { .. }
            | VmError::CodeOutOfRange { .. } | VmError::RangeMsg(_) => "Range",
        VmError::IndexOutOfBounds { .. } | VmError::IndexZero | VmError::IndexMsg(_) => "Index",
        VmError::ParseMsg(_) => "Parse",
        VmError::KeyMsg(_) => "Key",
        VmError::IoMsg(_) => "IO",
        VmError::PlainMsg(_) => "_",
        VmError::Io(_) => "IO",
        VmError::Generic(m) | VmError::Located { message: m, .. } => {
            zymbol_common::errkind::error_kind_of_message(m)
        }
        _ => "_",
    }
}

/// Write a register, dropping the value it held only if that value owns memory.
///
/// `*slot = v` runs `Value`'s drop glue — an out-of-line call — on whatever was
/// there, and what was there is nearly always an Int, a Bool or `Unit`: the
/// call was 10–20 % of the VM's time, in GO and Chaturanga as much as in a
/// counting loop (ZYVM-010, measured 2026-10-10). Forgetting a scalar loses
/// nothing, and `owns_memory` lists the scalars, so a variant added later is
/// dropped until someone says not. No `unsafe`: `mem::forget` is safe.
#[inline(always)]
fn put_reg(slot: &mut Value, v: Value) {
    let old = mem::replace(slot, v);
    if old.owns_memory() {
        drop(old);
    } else {
        mem::forget(old);
    }
}

/// Shrink the register stack to `len`, dropping only the values that own memory.
///
/// `Vec::truncate` runs `Value`'s drop glue — an out-of-line call — on every
/// register of the frame being left, and when a function returns most of them
/// hold an Int, a Bool or `Unit`, which own nothing: in `fib` every one of them
/// does (ZYVM-010, measured by ZyBench as IDEA-BEN-002).
#[inline]
fn truncate_regs(stack: &mut Vec<Value>, len: usize) {
    if len >= stack.len() {
        return;
    }
    for v in &mut stack[len..] {
        if v.owns_memory() {
            *v = Value::Unit; // the old value is dropped here, safely
        }
    }
    // SAFETY: `len` is below the current length, so every element in `0..len`
    // stays initialised. What is forgotten past `len` owns nothing — the loop
    // replaced each value that did — so nothing leaks; and were `owns_memory`
    // ever wrong, the cost would be a leak, never undefined behaviour.
    unsafe { stack.set_len(len) };
}

/// `coll[index]`: the `ArrayGet` instruction, and the comparator `$^`
/// evaluates without a call (2026-10-17) — one body, so the two cannot drift.
#[inline(always)]
fn vm_index_get(coll: &Value, index: &Value) -> Result<Value, VmError> {
    // A dictionary is addressed by KEY, and the key may be
    // computed (decision 7, DM-09). Checked before the index is
    // read as an Int, which is what used to make `d[clave]` a
    // type error here.
    if let (Value::NamedTuple(fields), Value::String(key)) =
        (coll, index)
    {
        // By hash, not by walking the pairs (GLB-132).
        match fields.get(key.as_str()) {
            Some(v) => return Ok(v.clone()),
            None => {
                let key = key.as_str().to_string();
                let available: Vec<String> = fields.keys().cloned().collect();
                return Err(VmError::KeyMsg(missing_key_msg(&key, &available)));
            }
        }
    }
    // Decision 11: a dictionary is addressed by KEY, never by
    // position. In a mutable dictionary a positional index is
    // fragile — adding a key changes what sits at each position.
    if let (Value::NamedTuple(fields), Value::Int(_)) =
        (coll, index)
    {
        let first = fields.first().map(|(k, _)| k.clone())
            .unwrap_or_else(|| "clave".to_string());
        return Err(VmError::TypeMsg(format!(
            "a dictionary is addressed by key, not by position\nhelp: use d[\"{}\"] — adding a key changes what sits at each position",
            first
        )));
    }
    // The words of the tree-walker for each of the two ways
    // this can fail (step 3.5b): a String reaches a dictionary
    // key, and anything else that is not an Int is not an index.
    let idx = match index {
        Value::Int(n) => *n,
        Value::String(_) => {
            let label = coll.type_label();
            return Err(VmError::TypeMsg(format!(
                "a String addresses a dictionary key, and this is {}", label)))
        }
        other => return Err(VmError::TypeMsg(format!(
            "index must be an integer, got {}", other.type_label()))),
    };
    let val = match coll {
        Value::Array(arr) => {
            let i = if idx == 0 { return Err(VmError::IndexZero);
            } else if idx < 0 { arr.len() as i64 + idx } else { idx - 1 };
            if i < 0 || i as usize >= arr.len() {
                return Err(VmError::IndexOutOfBounds { index: idx, length: arr.len() , container: "array" });
            }
            arr[i as usize].clone()
        }
        Value::Tuple(items) => {
            let i = if idx == 0 { return Err(VmError::IndexZero);
            } else if idx < 0 { items.len() as i64 + idx } else { idx - 1 };
            if i < 0 || i as usize >= items.len() {
                return Err(VmError::IndexOutOfBounds { index: idx, length: items.len() , container: "tuple" });
            }
            items[i as usize].clone()
        }
        Value::NamedTuple(fields) => {
            let i = if idx == 0 { return Err(VmError::IndexZero);
            } else if idx < 0 { fields.len() as i64 + idx } else { idx - 1 };
            if i < 0 || i as usize >= fields.len() {
                return Err(VmError::IndexOutOfBounds { index: idx, length: fields.len() , container: "named tuple" });
            }
            fields[i as usize].clone()
        }
        Value::String(s) => {
            // The count is kept by the text (PERF-05 b); an ASCII
            // text is read at its byte, any other from its nearest crumb
            // (GLB-139).
            let char_count = s.char_len();
            let i = if idx == 0 { return Err(VmError::IndexZero);
            } else if idx < 0 { char_count as i64 + idx } else { idx - 1 };
            if i < 0 || i as usize >= char_count {
                return Err(VmError::IndexOutOfBounds { index: idx, length: char_count , container: "string" });
            }
            let ch = if s.is_ascii_text() {
                s.as_bytes()[i as usize] as char
            } else {
                s.as_str()[s.char_byte(i as usize)..].chars().next().unwrap()
            };
            Value::Char(ch)
        }
        other => return Err(VmError::TypeMsg(format!(
            "cannot index into {} — expected array, tuple, or string", other.type_label()))),
    };
    Ok(val)
}

/// `x.field`: the `NamedTupleGet` instruction, and the comparator `$^`
/// evaluates without a call (2026-10-17) — one body, so the two cannot drift.
#[inline(always)]
fn vm_field_get(target: &Value, field_name: &str) -> Result<Value, VmError> {
    Ok(match target {
        Value::NamedTuple(fields) => {
            match fields.get(field_name) {
                Some(v) => v.clone(),
                None => {
                    let field_name = field_name.to_string();
                    let available: Vec<String> = fields.keys().cloned().collect();
                    return Err(VmError::KeyMsg(missing_key_msg(&field_name, &available)));
                }
            }
        }
        // A numeric field name is unreachable from source — the
        // parser refuses `a.1` in every engine — so an array
        // reaching here is the dot on the wrong collection, and
        // it gets the same message the tree-walker gives.
        Value::Array(arr) => {
            if let Ok(i) = field_name.parse::<usize>() {
                arr.get(i).cloned().unwrap_or(Value::Unit)
            } else {
                let field_name = field_name.to_string();
                let got = Value::Array(arr.clone()).type_label();
                return Err(VmError::TypeMsg(format!(
                    "the dot reaches a dictionary key, and this is {}\nhelp: use d.{} on a #(…) — for a position, use x[1]",
                    got, field_name
                )));
            }
        }
        Value::Tuple(_) => {
            let field_name = field_name.to_string();
            // A `##Type` (D1), declared: the words of the
            // name chose the family (GLB-099).
            return Err(VmError::TypeMsg(format!(
                "a positional tuple is addressed by position, not by name: '{}'\nhelp: use t[1] — names live in a dictionary, #(key: value)",
                field_name
            )));
        }
        other => {
            let got = other.type_label();
            let field_name = field_name.to_string();
            return Err(VmError::TypeMsg(format!(
                "the dot reaches a dictionary key, and this is {}\nhelp: use d.{} on a #(…) — for a position, use x[1]",
                got, field_name
            )));
        }
    })
}

/// `x$#`: the `ArrayLen` instruction, and the comparator `$^` evaluates
/// without a call (2026-10-17) — one body, so the two cannot drift.
#[inline(always)]
fn vm_len(v: &Value) -> Result<Value, VmError> {
    let n = match v {
        Value::Array(arr) => arr.len() as i64,
        Value::String(s) => s.char_len() as i64,  // counted once and kept (PERF-05 b)
        Value::Tuple(items) => items.len() as i64,
        Value::NamedTuple(fields) => fields.len() as i64,
        other => return Err(VmError::TypeMsg(format!("cannot get length of {} - only arrays, tuples, and strings have length", other.type_label()))),
    };
    Ok(Value::Int(n))
}

/// Whether a function can be run by `call_pure`: straight-line code — no jump,
/// no call, nothing that writes outside its own registers — made only of the
/// instructions `call_pure` knows, up to its first `Return`. That is what a
/// comparator such as `(a, b -> a.age < b.age)` compiles to (2026-10-17).
fn chunk_is_pure(chunk: &Chunk) -> bool {
    for ins in &chunk.instructions {
        let dst = match *ins {
            Instruction::Return(_) => return true,
            Instruction::LoadInt(d, _) | Instruction::LoadFloat(d, _) | Instruction::LoadBool(d, _)
            | Instruction::LoadStr(d, _) | Instruction::LoadChar(d, _) | Instruction::LoadUnit(d)
            | Instruction::CopyReg(d, _)
            | Instruction::CmpEq(d, _, _) | Instruction::CmpNe(d, _, _) | Instruction::CmpLt(d, _, _)
            | Instruction::CmpLe(d, _, _) | Instruction::CmpGt(d, _, _) | Instruction::CmpGe(d, _, _)
            | Instruction::NamedTupleGet(d, _, _) | Instruction::ArrayGet(d, _, _)
            | Instruction::ArrayLen(d, _) => d,
            _ => return false,
        };
        // The parameters are read in place and never written (`call_pure`):
        // a body that assigns one — `a = a.x` in a block — is called.
        if dst < 2 {
            return false;
        }
    }
    false
}

/// `Vec::push`, inline when there is room — the merge of `$^` reserves all it
/// needs up front, and the standard push was an out-of-line call per element
/// (2026-10-17).
#[inline(always)]
fn push_in_capacity(v: &mut Vec<Value>, x: Value) {
    let len = v.len();
    if len < v.capacity() {
        // SAFETY: there is room at `len`, past the initialised part.
        unsafe {
            std::ptr::write(v.as_mut_ptr().add(len), x);
            v.set_len(len + 1);
        }
    } else {
        v.push(x);
    }
}

/// Grow the register stack to `len` with `Unit`, kept inline: `resize_with`
/// was an out-of-line call once per call (2026-10-17). Never shrinks.
#[inline(always)]
fn grow_regs(stack: &mut Vec<Value>, len: usize) {
    let old = stack.len();
    if len <= old {
        return;
    }
    stack.reserve(len - old);
    // SAFETY: `reserve` made room for `len` values; every slot between the old
    // length and the new one is written before the length covers it.
    unsafe {
        let p = stack.as_mut_ptr();
        for i in old..len {
            std::ptr::write(p.add(i), Value::Unit);
        }
        stack.set_len(len);
    }
}

/// `Vec::push` for a frame, kept inline. The standard one was called out of
/// line from inside `exec`, once per call (2026-10-17).
#[inline(always)]
fn push_frame(stack: &mut Vec<FrameInfo>, frame: FrameInfo) {
    if stack.len() == stack.capacity() {
        stack.reserve(1);
    }
    let len = stack.len();
    // SAFETY: there is room for one more, reserved just above, and the slot at
    // `len` is past the initialised part, so nothing is overwritten.
    unsafe {
        std::ptr::write(stack.as_mut_ptr().add(len), frame);
        stack.set_len(len + 1);
    }
}

#[inline]
fn get_chunk(program: &CompiledProgram, chunk_idx: usize) -> &Chunk {
    // chunk_idx == usize::MAX OR u32::MAX as usize both indicate the main chunk
    if chunk_idx >= program.functions.len() {
        &program.main
    } else {
        &program.functions[chunk_idx]
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// VM — Sprint 5C: flat register stack
// ──────────────────────────────────────────────────────────────────────────────

/// What runs a subscript: the resolved path in, what the program printed out,
/// or the failure as `zymbol run` writes it.
pub type SubscriptRunner = std::rc::Rc<dyn Fn(&std::path::Path, &[String]) -> Result<(String, i32), String>>;

pub struct VM<W: Write> {
    /// Flat register stack: all registers of all frames concatenated.
    /// value_stack[base..] are the registers of the current (top) frame.
    value_stack: Vec<Value>,
    /// Frame metadata stack (no registers — those live in value_stack)
    frame_stack: Vec<FrameInfo>,
    /// Scratch buffer for TailCall arg staging — reused, no alloc per call
    tco_buf: Vec<Value>,
    /// Pending output param writeback set by SetupOutputWriteback, consumed by Call
    pending_output_writeback: Vec<(usize, Reg)>,
    /// Interned string pool — ZyStr for each entry, shared across LoadStr calls
    string_rcs: Vec<ZyStr>,
    /// The registers of a comparator `$^` runs without a frame (`call_pure`),
    /// kept between comparisons so they are not allocated for each one.
    pure_regs: Vec<Value>,
    /// Active numeral mode: block base codepoint (0x0030 = ASCII default).
    numeral_mode: u32,
    /// Module-level global variables (mutable, shared across all calls)
    global_vars: Vec<Value>,
    /// Globals ended by `\`, and the name each one had, so a later read can say
    /// what happened instead of «'x' is undefined» (GLB-008). A map and not a
    /// set because the message needs the name and `LoadGlobal` only carries an
    /// index. Assigning the name again revives it, which `StoreGlobal` does.
    destroyed_globals: std::collections::HashMap<u16, String>,
    /// Module state taken out of its slot for an edit in place: the slot index
    /// and the absolute register that holds the value meanwhile. Set by
    /// `DetachGlobal`, cleared by the `StoreGlobal` that follows the edit; if
    /// the edit fails instead, the value goes back to the slot (ZYVM-003).
    detached_global: Option<(u16, usize)>,
    /// An element taken out of its collection for an edit in place: the
    /// register of the collection, the path to the element, and the register
    /// that holds it meanwhile. Set by `DetachAt`, cleared by the write that
    /// puts the edited element back; if the edit fails instead, the element
    /// goes back untouched (ZYVM-036).
    detached_at: Option<(usize, Rc<Items<Value>>, usize)>,
    /// Absolute value-stack slots of function locals ended with `\` that have
    /// not been assigned since (ZYVM-005). Empty unless a program destroys one.
    destroyed_slots: std::collections::HashSet<usize>,
    /// CLI arguments passed after the script path (argv[1..], skipping --vm flags)
    cli_args: Vec<String>,
    /// Runs a subscript `</ file />` as `zymbol run --vm` runs a program
    /// (GLB-017 I). The CLI installs it; a program built into a standalone
    /// executable has none, and its subscripts are refused.
    subscript_runner: Option<SubscriptRunner>,
    /// The code a top-level `<~ n` asked the program to end with (GAP-ZYB-006).
    exit_code: Option<i64>,
    /// The instruction the dispatch loop is on, and which chunk it belongs to
    /// (`u32::MAX` = the main chunk). Written once per instruction so that an
    /// error leaving the loop can be told where it came from — the loop's own
    /// `ip` is a local, and by the time `?` has carried the error out of `run`
    /// there is nothing left to ask.
    cur_ip: u32,
    cur_chunk: u32,
    /// The error `raise!` is carrying to a handler, between the jump and the
    /// `TryLand` that receives it.
    in_flight: Option<Pending>,
    /// The terminal `>>|` and its kin draw on, `@~` waits on and `<<` reads
    /// from (3.1). `BasicTerminal` until the embedder installs another; the
    /// CLI installs the native one, `--keys` the virtual one.
    terminal: Box<dyn host::Terminal>,
    /// The clock, `std/random`'s seed, `std/net` and `std/db` (3.1).
    host: Box<dyn host::Host>,
    /// How many `>>|` blocks are open, and how many of those the terminal
    /// draws itself — where a `>>` goes to `terminal.write` instead of to
    /// `output` (the virtual screen of `--keys`).
    tui_open: u32,
    tui_captured: u32,
    output: W,
}

impl<W: Write> VM<W> {
    /// A new frame starts at `base`, and every slot from there up belongs to
    /// it: a mark left by a frame that already returned is not its business.
    /// The marks are absolute, so without this a function that destroyed its
    /// parameter failed the NEXT time it was called — `>> p` read the previous
    /// call's mark (GLB-055, found on 2026-09-25 by calling it twice).
    fn forget_destroyed_from(&mut self, base: usize) {
        if !self.destroyed_slots.is_empty() {
            self.destroyed_slots.retain(|&slot| slot < base);
        }
    }

    pub fn new(output: W) -> Self {
        Self {
            value_stack: Vec::with_capacity(4096),  // ~160KB, covers deep recursion
            frame_stack: Vec::with_capacity(256),
            tco_buf: Vec::with_capacity(16),
            pending_output_writeback: Vec::new(),
            string_rcs: Vec::new(),
            pure_regs: Vec::new(),
            numeral_mode: 0x0030, // ASCII_BASE default
            global_vars: Vec::new(),
            destroyed_globals: std::collections::HashMap::new(),
            detached_global: None,
            detached_at: None,
            destroyed_slots: std::collections::HashSet::new(),
            cli_args: Vec::new(),
            subscript_runner: None,
            exit_code: None,
            cur_ip: 0,
            cur_chunk: u32::MAX,
            in_flight: None,
            terminal: Box::new(host::BasicTerminal),
            host: Box::new(host::BasicHost),
            tui_open: 0,
            tui_captured: 0,
            output,
        }
    }

    /// Set CLI arguments before running (argv after the script path, minus VM flags).
    /// Install the runner for `</ file />` (GLB-017 I).
    pub fn set_subscript_runner(&mut self, runner: SubscriptRunner) {
        self.subscript_runner = Some(runner);
    }

    pub fn set_cli_args(&mut self, args: Vec<String>) {
        self.cli_args = args;
    }

    /// `zymbol run --keys FILE` (D11): see the tree-walker's `set_keys`. It
    /// replaces the terminal, and nothing else.
    pub fn set_keys(&mut self, keys: zymbol_common::vscreen::KeyScript) {
        self.terminal = Box::new(host::Headless::new(keys));
    }

    /// The terminal the program runs on (see [`host::Terminal`]).
    pub fn set_terminal(&mut self, terminal: Box<dyn host::Terminal>) {
        self.terminal = terminal;
    }

    /// The clock, the network and the database (see [`host::Host`]).
    pub fn set_host(&mut self, host: Box<dyn host::Host>) {
        self.host = host;
    }

    /// The exit status a top-level `<~ n` asked for, if the program asked
    /// (GAP-ZYB-006).
    pub fn exit_code(&self) -> Option<i64> {
        self.exit_code
    }

    /// Stringify a value under the active numeral mode.
    ///
    /// Mirrors `Value::to_string_repr()` except every digit — including the ones
    /// nested in arrays and tuples — maps through `self.numeral_mode`. Used by
    /// every string-building instruction (ConcatStr, ConcatBuild, BuildStr,
    /// PrintAt) so `#d0d9#` reaches strings, not just bare `>>`.
    fn numeral_repr(&self, v: &Value) -> String {
        if self.numeral_mode == ASCII_BASE {
            return v.to_string_repr();
        }
        v.to_display_in(self.numeral_mode)
    }

    pub fn run(&mut self, program: &CompiledProgram) -> Result<(), VmError> {
        match self.run_inner(program) {
            Ok(()) => Ok(()),
            // The one place a VM error learns where it came from: `cur_ip` and
            // `cur_chunk` still hold the instruction that raised, and the chunk
            // knows which line of which file it was compiled from.
            Err(e) => Err(self.locate(e, program)),
        }
    }

    /// Attach the failing instruction's source position, when the program was
    /// compiled with one. A chunk with no `src` (an older bundle, or one built
    /// before positions existed) reports nothing rather than line 0.
    /// The source line of the instruction at `ip` of a chunk (`u32::MAX` is
    /// the main one), or 0 when it has none.
    fn line_at(program: &CompiledProgram, chunk: u32, ip: u32) -> u32 {
        let c = if chunk == u32::MAX {
            &program.main
        } else {
            match program.functions.get(chunk as usize) {
                Some(c) => c,
                None => return 0,
            }
        };
        c.src.get(ip as usize).map(|p| p.line).unwrap_or(0)
    }

    fn locate(&self, err: VmError, program: &CompiledProgram) -> VmError {
        // Already located — an inner frame that knew better wins.
        if matches!(err, VmError::Located { .. }) {
            return err;
        }
        let chunk = if self.cur_chunk == u32::MAX {
            &program.main
        } else {
            match program.functions.get(self.cur_chunk as usize) {
                Some(c) => c,
                None => return err,
            }
        };
        let mut pos = match chunk.src.get(self.cur_ip as usize) {
            Some(p) => *p,
            None => return err,
        };
        // A lambda whose body is an expression has no statement, so its
        // instructions carry no line: the error is at the statement running,
        // the one that called it — the call instruction just before the return
        // address the caller's frame saved. Where the tree-walker and zyjs
        // name that statement, the VM said nothing (ZYVM-012).
        if pos.line == 0 {
            for f in self.frame_stack.iter().rev().skip(1) {
                if f.ip == 0 {
                    continue;
                }
                let line = Self::line_at(program, f.chunk_idx, f.ip - 1);
                if line > 0 {
                    let c = if f.chunk_idx == u32::MAX { &program.main } else { &program.functions[f.chunk_idx as usize] };
                    pos = c.src[(f.ip - 1) as usize];
                    break;
                }
            }
        }
        if pos.line == 0 {
            return err;
        }
        let Some(file) = program.files.get(pos.file as usize) else { return err };
        if file.is_empty() {
            return err;
        }
        VmError::Located {
            message: err.to_string(),
            file: file.clone(),
            line: pos.line,
            column: pos.column,
        }
    }

    fn run_inner(&mut self, program: &CompiledProgram) -> Result<(), VmError> {
        // Reset flat stack for this execution
        self.value_stack.clear();
        self.frame_stack.clear();
        // Pre-allocate to avoid Vec reallocation during deep recursion.
        // 128K Value slots (~2MB) covers fib(30)'s 2.7M-call stack depth of ≤30.
        if self.value_stack.capacity() < (1 << 17) {
            self.value_stack.reserve((1 << 17) - self.value_stack.capacity());
        }
        if self.frame_stack.capacity() < 1024 {
            self.frame_stack.reserve(1024 - self.frame_stack.capacity());
        }

        // Pre-intern string pool: O(n) once, then LoadStr is O(1) Rc clone
        self.string_rcs = program.string_pool.iter().map(|s| ZyStr::from_str_ref(s)).collect();

        // Initialize global variables from program inits
        self.global_vars = program.global_var_inits.iter().map(global_init_value).collect();

        // Push initial frame for main chunk
        let num_regs = program.main.num_registers as usize;
        self.value_stack.resize_with(num_regs, || Value::Unit);
        let main_frame = FrameInfo {
            base: 0,
            ip: 0,
            chunk_idx: u32::MAX,
            return_reg: 0,
            catch_ip: u32::MAX,
            error: None,
            writeback: None,
        };
        self.frame_stack.push(main_frame);

        let result = self.exec(program, 0).map(|_| ());
        // The terminal is given back on every way out, error included.
        self.terminal.release();
        self.tui_open = 0;
        self.tui_captured = 0;
        self.in_flight = None;
        result
    }

    /// The dispatch loop: run from the frame on top of the stack until the frame
    /// at index `floor` returns, and hand back what it returned.
    ///
    /// `run` enters it once, at the main frame. A higher-order operator enters it
    /// again for each call it makes, after pushing the callee's frame — so the
    /// function `$>` calls runs on the same loop as everything else. It used to
    /// run on a second, smaller loop that knew 96 of the instructions and skipped
    /// the rest in silence: `["a,b"]$> (s -> s$/ ',')` answered `[()]` (ZYVM-004).
    ///
    /// An error with no handler at or above `floor` unwinds to `floor` and
    /// returns, and the operator raises it in the loop outside — where the
    /// `!?` around the `$>` can meet it.
    fn exec(&mut self, program: &CompiledProgram, floor: usize) -> Result<Value, VmError> {
        // Local variables — avoid frame_stack.last() overhead on every instruction
        let (mut ip, mut chunk_idx, mut base): (usize, usize, usize) = {
            let top = self.frame_stack.last().unwrap();
            (top.ip as usize, top.chunk_idx as usize, top.base as usize)
        };
        // The current function's code, fetched again only when `chunk_idx` changes
        // — at a call, a return, a handler — not on every instruction (2026-10-17).
        let mut chunk_ref: &Chunk = get_chunk(program, chunk_idx);

        // ── Hot-path register access macros ──────────────────────────────────
        // SAFETY: base + reg < value_stack.len() by compiler construction.
        macro_rules! rreg {
            ($r:expr) => { unsafe { self.value_stack.get_unchecked(base + $r as usize) } }
        }
        macro_rules! wreg {
            ($r:expr, $v:expr) => {{
                let __v = $v;
                put_reg(unsafe { self.value_stack.get_unchecked_mut(base + $r as usize) }, __v)
            }}
        }
        // ri!: read register as Int for a POSITION — an index, a count, a
        // repetition. Not for an arithmetic operand: those go through `ri2!`,
        // which knows which operator asked and can therefore say so.
        //
        // This macro used to carry the `+ is arithmetic only …` guidance for a
        // String, because it was the only Int reader and `+` was the commonest
        // way to reach it. That made the message a property of the code route
        // rather than of the operator (ZYVM-002): `7 - "a"` quoted the guidance
        // for `+`, and `arr["x"]` would have quoted it too.
        macro_rules! ri {
            ($r:expr) => {
                match unsafe { self.value_stack.get_unchecked(base + $r as usize) } {
                    Value::Int(n) => *n,
                    other => raise!(VmError::TypeError { expected: "a number", got: other.type_name().to_string() }),
                }
            }
        }
        // rf!: read register as Float (Int coerced), raise TypeError on mismatch.
        // As with `ri!`, arithmetic operands use `rf2!` instead.
        macro_rules! rf {
            ($r:expr) => {
                match unsafe { self.value_stack.get_unchecked(base + $r as usize) } {
                    Value::Float(n) => *n,
                    Value::Int(n) => *n as f64,
                    other => raise!(VmError::TypeError { expected: "Float", got: other.type_name().to_string() }),
                }
            }
        }
        // ri2!/rf2!: read BOTH arithmetic operands, and on failure raise the
        // tree-walker's message for the operator that asked (ZYVM-002).
        //
        // The message is built in a first step that ends the borrow of
        // `value_stack`, because `raise!` needs `self` mutably — the reason
        // these are not one expression.
        macro_rules! ri2 {
            ($a:expr, $b:expr, $op:expr) => {{
                let read = match (rreg!($a), rreg!($b)) {
                    (Value::Int(x), Value::Int(y)) => Ok((*x, *y)),
                    (va, vb) => Err(arith_type_error($op, va, vb)),
                };
                match read { Ok(v) => v, Err(msg) => raise!(VmError::TypeMsg(msg)) }
            }}
        }
        macro_rules! rf2 {
            ($a:expr, $b:expr, $op:expr) => {{
                let read = match (rreg!($a), rreg!($b)) {
                    (Value::Float(x), Value::Float(y)) => Ok((*x, *y)),
                    (Value::Float(x), Value::Int(y))   => Ok((*x, *y as f64)),
                    (Value::Int(x), Value::Float(y))   => Ok((*x as f64, *y)),
                    (Value::Int(x), Value::Int(y))     => Ok((*x as f64, *y as f64)),
                    (va, vb) => Err(arith_type_error($op, va, vb)),
                };
                match read { Ok(v) => v, Err(msg) => raise!(VmError::TypeMsg(msg)) }
            }}
        }
        // The immediate forms: the other operand is the literal the compiler
        // folded in, so the message names it exactly as the general form would.
        macro_rules! ri_imm {
            ($r:expr, $imm:expr, $op:expr) => {{
                let read = match rreg!($r) {
                    Value::Int(x) => Ok(*x),
                    va => Err(arith_type_error($op, va, &Value::Int($imm as i64))),
                };
                match read { Ok(v) => v, Err(msg) => raise!(VmError::TypeMsg(msg)) }
            }}
        }

        // raise_kind!: carry an error to the nearest armed handler at or above
        // `floor`, with its kind already decided. A rethrow uses this directly,
        // so the error leaves with the kind it arrived with.
        //
        // L16 fix: an error raised inside a called function must reach a catch
        // armed in ANY ancestor frame, not just the top one. Walk the frame stack
        // for the nearest active catch, pop the frames above it (releasing their
        // registers), and resume at the catch — whose `TryLand` receives the
        // error from `in_flight`.
        //
        // Never write one inside a `for`/`while`/`loop` of an instruction: the
        // `continue` below would continue THAT loop, and a label cannot reach
        // into a macro. Break out with the error and raise after the loop.
        macro_rules! raise_kind {
            ($e:expr, $kind:expr) => {{
                let _err: VmError = $e;
                let _kind: &'static str = $kind;
                // An edit of module state that failed: the value it was
                // editing goes back to its slot, untouched — the edit
                // instructions validate before they write.
                // The element first: its collection may be what the slot below
                // gets back.
                if let Some((root, path, abs)) = self.detached_at.take() {
                    let v = self.value_stack[abs].clone();
                    if let Some(place) = place_in(&mut self.value_stack[root], &path) {
                        *place = v;
                    }
                }
                if let Some((g, abs)) = self.detached_global.take() {
                    // A clone, not a move: the register may be a script
                    // variable's own, whose mirror slot was detached, and it
                    // keeps its value.
                    let v = self.value_stack[abs].clone();
                    if let Some(slot) = self.global_vars.get_mut(g as usize) {
                        *slot = v;
                    }
                }
                let target = self.frame_stack.iter()
                    .rposition(|f| f.catch_ip != u32::MAX)
                    .filter(|&t| t >= floor);
                if let Some(target) = target {
                    while self.frame_stack.len() - 1 > target {
                        let callee = self.frame_stack.pop().unwrap();
                        let callee_base = callee.base as usize;
                        // What a frame was lent goes back to its caller as the
                        // function left it: it worked on the caller's own
                        // value, so what it wrote before failing is written
                        // (S1). A frame further down gets it the same way when
                        // its turn to be popped comes.
                        if let Some(wb) = callee.writeback {
                            let caller_base = self.frame_stack.last().unwrap().base as usize;
                            for &(param_idx, caller_reg) in wb.iter() {
                                let v = mem::replace(
                                    &mut self.value_stack[callee_base + param_idx],
                                    Value::Unit,
                                );
                                self.value_stack[caller_base + caller_reg as usize] = v;
                            }
                        }
                        truncate_regs(&mut self.value_stack, callee_base);
                    }
                    let catch = {
                        let frame = self.frame_stack.last_mut().unwrap();
                        base = frame.base as usize;
                        chunk_idx = frame.chunk_idx as usize;
                        chunk_ref = get_chunk(program, chunk_idx);
                        // Disarmed until `TryLand` re-arms the one outside it: an
                        // error raised before then must not come back here.
                        std::mem::replace(&mut frame.catch_ip, u32::MAX)
                    };
                    self.in_flight = Some(Pending {
                        tag: 0,
                        err: _err,
                        kind: _kind,
                        origin_ip: self.cur_ip,
                        origin_chunk: self.cur_chunk,
                    });
                    ip = catch as usize;
                    continue;
                }
                // Nothing here meets it. A nested run gives back the frames it
                // pushed, so the operator that started it sees the stack it had.
                if floor > 0 && self.frame_stack.len() > floor {
                    let floor_base = self.frame_stack[floor].base as usize;
                    self.frame_stack.truncate(floor);
                    truncate_regs(&mut self.value_stack, floor_base);
                }
                return Err(_err);
            }};
        }
        macro_rules! raise {
            ($e:expr) => {{
                let _err: VmError = $e;
                let _kind = vm_error_kind(&_err);
                raise_kind!(_err, _kind)
            }};
        }

        // A `##Memory` the allocator left pending (D-35), raised where a
        // program can go on growing without end: a call, and a jump back to the
        // top of a loop — where `##Depth` is checked too. Checking before every
        // instruction cost 4–6 % of the instructions of `bench_recursion`
        // (callgrind, 2026-12-15); here it is one load of an atomic per turn.
        macro_rules! memory_check {
            () => {{
                if zymbol_common::memory::pending() {
                    if let Some(m) = zymbol_common::memory::take_pending() {
                        raise!(VmError::Generic(m));
                    }
                }
            }};
        }

        // An integer result, or the overflow the tree-walker would have raised.
        // Every integer instruction goes through this: the VM used to use the
        // `wrapping_*` family throughout, so `10 ^ 20` answered with the low 64
        // bits of the true product and no program could tell.
        macro_rules! iop {
            ($v:expr, $a:expr, $op:expr, $b:expr) => {
                match $v {
                    Some(n) => n,
                    None => raise!(VmError::IntOverflow { a: $a, op: $op, b: $b }),
                }
            };
        }

        // Ordering comparison, raising the tree-walker's error when the two
        // values are not comparable (a number against non-numeric text).
        // rb2!: both logical operands as Bool, or the tree-walker's refusal.
        // The left operand is reported first, as there — `7 && "a"` names the 7.
        macro_rules! rb2 {
            ($a:expr, $b:expr, $op:expr) => {{
                let read = match (rreg!($a), rreg!($b)) {
                    (Value::Bool(x), Value::Bool(y)) => Ok((*x, *y)),
                    (va, vb) => Err(logical_type_error($op, if matches!(va, Value::Bool(_)) { vb } else { va })),
                };
                // A wrong TYPE is a `##Type` (D1; GLB-091).
                match read { Ok(v) => v, Err(msg) => raise!(VmError::TypeMsg(msg)) }
            }}
        }
        // rn!: the operand of unary `-`. Its refusal used to come out of `ri!`
        // as the guidance for `+` (ZYVM-002): `-"a"` was refused with advice
        // about concatenation.
        macro_rules! rn {
            ($r:expr) => {{
                let read = match rreg!($r) {
                    Value::Int(n)   => Ok(*n),
                    va => Err(format!("negation requires numeric operand, got {}", va.type_name())),
                };
                match read { Ok(v) => v, Err(msg) => raise!(VmError::TypeMsg(msg)) }
            }}
        }
        macro_rules! ord_or_raise {
            ($a:expr, $b:expr, $op:expr) => {
                match cmp_order(rreg!($a), rreg!($b)) {
                    Some(r) => r,
                    None => raise!(cmp_order_error(rreg!($a), rreg!($b), $op)),
                }
            };
        }
        // The same rule against a folded literal. The Int case is answered
        // without building a Value, so the loop counter pays nothing for it.
        macro_rules! ord_imm_or_raise {
            ($r:expr, $imm:expr, $op:expr) => {{
                match rreg!($r) {
                    Value::Int(n) => { let n = *n; let i = $imm as i64; if n < i { -1 } else if n > i { 1 } else { 0 } }
                    _ => {
                        let rhs = Value::Int($imm as i64);
                        let read = match cmp_order(rreg!($r), &rhs) {
                            Some(r) => Ok(r),
                            None => Err(cmp_order_error(rreg!($r), &rhs, $op)),
                        };
                        match read { Ok(r) => r, Err(e) => raise!(e) }
                    }
                }
            }};
        }


        loop {
            // chunk borrows only from `program` — no conflict with `self.value_stack`
            let chunk = chunk_ref;
            if ip >= chunk.instructions.len() {
                // Fell off end of chunk — implicit return Unit
                if self.frame_stack.len() == 1 {
                    return Ok(Value::Unit);
                }
                // The frame a higher-order operator pushed ran off its end.
                if self.frame_stack.len() - 1 == floor {
                    self.frame_stack.pop();
                    truncate_regs(&mut self.value_stack, base);
                    return Ok(Value::Unit);
                }
                let (return_reg, wb) = {
                    let frame = self.frame_stack.last().unwrap();
                    let wb: Vec<(u16, Value)> = if let Some(writeback) = &frame.writeback {
                        writeback.iter()
                            .map(|&(param_idx, caller_reg)| {
                                (caller_reg, self.value_stack[base + param_idx].clone())
                            })
                            .collect()
                    } else {
                        Vec::new()
                    };
                    (frame.return_reg, wb)
                };
                self.frame_stack.pop();
                // Truncate: remove callee's registers from flat stack
                truncate_regs(&mut self.value_stack, base);
                // Restore caller's base
                base = self.frame_stack.last().unwrap().base as usize;
                // Write Unit as return value
                self.value_stack[base + return_reg as usize] = Value::Unit;
                // Apply output param writeback
                for (caller_reg, val) in wb {
                    self.value_stack[base + caller_reg as usize] = val;
                }
                // Restore caller's ip and chunk_idx
                let caller = self.frame_stack.last().unwrap();
                ip = caller.ip as usize;
                chunk_idx = caller.chunk_idx as usize;
                chunk_ref = get_chunk(program, chunk_idx);
                continue;
            }

            // Reference (no clone!) — safe because chunk borrows from program, not self
            // SAFETY: `ip < chunk.instructions.len()` — the block above leaves
            // the iteration (`continue` or `return`) whenever it is not.
            let instr = unsafe { chunk.instructions.get_unchecked(ip) };
            // Where we are, for whoever has to report an error. Two stores of a
            // register-resident u32; the alternative was threading a position
            // through every `?` in the match below.
            self.cur_ip = ip as u32;
            self.cur_chunk = chunk_idx as u32;
            // Advance IP before executing (branches will override this)
            ip += 1;
            // One instruction dispatched: the VM's unit of work (`--count`).
            zymbol_common::count::step();
            // Use & patterns to copy Copy fields without cloning the instruction
            match instr {
                // ── Literals ────────────────────────────────────────────────
                &Instruction::LoadInt(dst, n)    => wreg!(dst, Value::Int(n)),
                &Instruction::LoadFloat(dst, n)  => wreg!(dst, Value::Float(n)),
                &Instruction::LoadBool(dst, b)   => wreg!(dst, Value::Bool(b)),
                &Instruction::LoadStr(dst, idx)  => {
                    wreg!(dst, Value::String(self.string_rcs[idx as usize].clone()));
                }
                &Instruction::LoadChar(dst, c)   => wreg!(dst, Value::Char(c)),
                &Instruction::LoadUnit(dst)       => wreg!(dst, Value::Unit),

                // ── Register moves ──────────────────────────────────────────
                &Instruction::CopyReg(dst, src) => {
                    let v = rreg!(src).clone();
                    wreg!(dst, v);
                }
                &Instruction::MoveReg(dst, src) => {
                    let v = mem::replace(
                        unsafe { self.value_stack.get_unchecked_mut(base + src as usize) },
                        Value::Unit,
                    );
                    unsafe { *self.value_stack.get_unchecked_mut(base + dst as usize) = v; }
                }

                // ── Integer arithmetic — dynamic dispatch for Float registers ──
                // The compiler selects AddInt/etc. for registers of Unknown static type
                // (e.g., from ArrayGet). At runtime we fall back to Float arithmetic
                // when either operand is Float, matching tree-walker behaviour.
                &Instruction::AddInt(dst, a, b) => {
                    if matches!(unsafe { self.value_stack.get_unchecked(base + a as usize) }, Value::Float(_))
                    || matches!(unsafe { self.value_stack.get_unchecked(base + b as usize) }, Value::Float(_)) {
                        let (fa, fb) = rf2!(a, b, "+"); wreg!(dst, Value::Float(fa + fb));
                    } else { let (va, vb) = ri2!(a, b, "+"); wreg!(dst, Value::Int(iop!(num::add(va, vb), va, "+", vb))); }
                }
                &Instruction::SubInt(dst, a, b) => {
                    if matches!(unsafe { self.value_stack.get_unchecked(base + a as usize) }, Value::Float(_))
                    || matches!(unsafe { self.value_stack.get_unchecked(base + b as usize) }, Value::Float(_)) {
                        let (fa, fb) = rf2!(a, b, "-"); wreg!(dst, Value::Float(fa - fb));
                    } else { let (va, vb) = ri2!(a, b, "-"); wreg!(dst, Value::Int(iop!(num::sub(va, vb), va, "-", vb))); }
                }
                &Instruction::MulInt(dst, a, b) => {
                    if matches!(unsafe { self.value_stack.get_unchecked(base + a as usize) }, Value::Float(_))
                    || matches!(unsafe { self.value_stack.get_unchecked(base + b as usize) }, Value::Float(_)) {
                        let (fa, fb) = rf2!(a, b, "*"); wreg!(dst, Value::Float(fa * fb));
                    } else { let (va, vb) = ri2!(a, b, "*"); wreg!(dst, Value::Int(iop!(num::mul(va, vb), va, "*", vb))); }
                }
                // `/!`: two Ints and nothing else (D-02, D-11).
                &Instruction::DivInt(dst, a, b) => {
                    let (va, vb) = ri2!(a, b, "/!");
                    if vb == 0 { raise!(VmError::DivisionByZero); }
                    wreg!(dst, Value::Int(num::int_div(va, vb)));
                }
                &Instruction::ModInt(dst, a, b) => {
                    if matches!(unsafe { self.value_stack.get_unchecked(base + a as usize) }, Value::Float(_))
                    || matches!(unsafe { self.value_stack.get_unchecked(base + b as usize) }, Value::Float(_)) {
                        let (fa, fb) = rf2!(a, b, "%");
                        // As in the integer branch below and in `DivFloat`: a
                        // zero divisor is an error whichever type it was written
                        // as, not a NaN.
                        if fb == 0.0 { raise!(VmError::ModuloByZero); }
                        wreg!(dst, Value::Float(fa % fb));
                    } else {
                        let (va, vb) = ri2!(a, b, "%");
                        if vb == 0 { raise!(VmError::ModuloByZero); }
                        wreg!(dst, Value::Int(va % vb));
                    }
                }
                &Instruction::PowInt(dst, a, b) => {
                    if matches!(unsafe { self.value_stack.get_unchecked(base + a as usize) }, Value::Float(_))
                    || matches!(unsafe { self.value_stack.get_unchecked(base + b as usize) }, Value::Float(_)) {
                        let (fa, fb) = rf2!(a, b, "^"); wreg!(dst, Value::Float(fa.powf(fb)));
                    } else {
                        let (va, vb) = ri2!(a, b, "^");
                        // A negative exponent is a float operation, as in the
                        // tree-walker. This used to answer Int(0), so `2 ^ -2`
                        // was 0 here and 0.25 there.
                        if vb < 0 {
                            wreg!(dst, Value::Float((va as f64).powf(vb as f64)));
                        } else {
                            let e = u32::try_from(vb).unwrap_or(u32::MAX);
                            wreg!(dst, Value::Int(iop!(num::pow(va, e), va, "^", vb)));
                        }
                    }
                }
                &Instruction::NegInt(dst, src) => {
                    if matches!(unsafe { self.value_stack.get_unchecked(base + src as usize) }, Value::Float(_)) {
                        let v = rf!(src); wreg!(dst, Value::Float(-v));
                    } else { let v = rn!(src); wreg!(dst, Value::Int(-v)); }
                }

                // ── Integer immediate variants ──────────────────────────────
                &Instruction::AddIntImm(dst, src, imm) => {
                    if matches!(unsafe { self.value_stack.get_unchecked(base + src as usize) }, Value::Float(_)) {
                        let v = rf!(src); wreg!(dst, Value::Float(v + imm as f64));
                    } else { let v = ri_imm!(src, imm, "+"); wreg!(dst, Value::Int(iop!(num::add(v, imm as i64), v, "+", imm as i64))); }
                }
                &Instruction::SubIntImm(dst, src, imm) => {
                    if matches!(unsafe { self.value_stack.get_unchecked(base + src as usize) }, Value::Float(_)) {
                        let v = rf!(src); wreg!(dst, Value::Float(v - imm as f64));
                    } else { let v = ri_imm!(src, imm, "-"); wreg!(dst, Value::Int(iop!(num::sub(v, imm as i64), v, "-", imm as i64))); }
                }
                &Instruction::MulIntImm(dst, src, imm) => {
                    if matches!(unsafe { self.value_stack.get_unchecked(base + src as usize) }, Value::Float(_)) {
                        let v = rf!(src); wreg!(dst, Value::Float(v * imm as f64));
                    } else { let v = ri_imm!(src, imm, "*"); wreg!(dst, Value::Int(iop!(num::mul(v, imm as i64), v, "*", imm as i64))); }
                }
                &Instruction::CmpEqImm(dst, src, imm) => {
                    match num_eq_imm(rreg!(src), imm as i64) {
                        Some(r) => wreg!(dst, Value::Bool(r)),
                        None => wreg!(dst, Value::Bool(false)),
                    }
                }
                &Instruction::CmpNeImm(dst, src, imm) => {
                    match num_eq_imm(rreg!(src), imm as i64) {
                        Some(r) => wreg!(dst, Value::Bool(!r)),
                        None => wreg!(dst, Value::Bool(true)),
                    }
                }
                // The immediate comparisons keep the Int fast path — this is
                // the loop counter's instruction — and hand everything else to
                // the same ordering rule the general form uses. They used to
                // read the register through `ri!`, so `'a' < 7` was refused
                // here as "this needs a number and got Char" and there as
                // "cannot compare values with operator '<': Char and Int":
                // one comparison, two refusals, decided by whether the
                // right-hand side happened to be a literal small enough to fold.
                &Instruction::CmpLtImm(dst, src, imm) => { let r = ord_imm_or_raise!(src, imm, "<"); wreg!(dst, Value::Bool(ord_lt(r))); }
                &Instruction::CmpLeImm(dst, src, imm) => { let r = ord_imm_or_raise!(src, imm, "<="); wreg!(dst, Value::Bool(ord_le(r))); }
                &Instruction::CmpGtImm(dst, src, imm) => { let r = ord_imm_or_raise!(src, imm, ">"); wreg!(dst, Value::Bool(ord_gt(r))); }
                &Instruction::CmpGeImm(dst, src, imm) => { let r = ord_imm_or_raise!(src, imm, ">="); wreg!(dst, Value::Bool(ord_ge(r))); }

                // ── Float arithmetic ────────────────────────────────────────
                &Instruction::AddFloat(dst, a, b) => { let (va, vb) = rf2!(a, b, "+"); wreg!(dst, Value::Float(va + vb)); }
                &Instruction::SubFloat(dst, a, b) => { let (va, vb) = rf2!(a, b, "-"); wreg!(dst, Value::Float(va - vb)); }
                &Instruction::MulFloat(dst, a, b) => { let (va, vb) = rf2!(a, b, "*"); wreg!(dst, Value::Float(va * vb)); }
                // `/`: a Float whatever the operands are (D-01).
                &Instruction::DivFloat(dst, a, b) => {
                    let ints = match (rreg!(a), rreg!(b)) {
                        (Value::Int(x), Value::Int(y)) => Some((*x, *y)),
                        _ => None,
                    };
                    let q = match ints {
                        Some((_, 0)) => raise!(VmError::DivisionByZero),
                        Some((x, y)) => num::div(x, y),
                        None => {
                            let (va, vb) = rf2!(a, b, "/");
                            if vb == 0.0 { raise!(VmError::DivisionByZero); }
                            va / vb
                        }
                    };
                    wreg!(dst, Value::Float(q));
                }
                &Instruction::PowFloat(dst, a, b) => { let (va, vb) = rf2!(a, b, "^"); wreg!(dst, Value::Float(va.powf(vb))); }
                &Instruction::NegFloat(dst, src)  => {
                    let read = match rreg!(src) {
                        Value::Float(n) => Ok(*n),
                        Value::Int(n)   => Ok(*n as f64),
                        va => Err(format!("negation requires numeric operand, got {}", va.type_name())),
                    };
                    let v = match read { Ok(v) => v, Err(msg) => raise!(VmError::TypeMsg(msg)) };
                    wreg!(dst, Value::Float(-v));
                }

                // ── Type conversion ─────────────────────────────────────────
                &Instruction::IntToFloat(dst, src) => {
                    let v = match rreg!(src) {
                        Value::Int(n)   => *n as f64,
                        Value::Float(f) => *f,
                        other => raise!(VmError::TypeMsg(numeric_cast_refusal("##.", other.type_name()))),
                    };
                    wreg!(dst, Value::Float(v));
                }
                &Instruction::FloatToIntRound(dst, src) => {
                    let v = match rreg!(src) {
                        Value::Float(f) => match num::from_f64(f.round()) {
                            Some(n) => n,
                            None => raise!(VmError::CastOverflow { op: "###" }),
                        },
                        Value::Int(n)   => *n,
                        other => raise!(VmError::TypeMsg(numeric_cast_refusal("###", other.type_name()))),
                    };
                    wreg!(dst, Value::Int(v));
                }
                // Retired with `##'` (D-24): the compiler never emits it, and
                // the slot only keeps the numbering of the opcodes after it.
                &Instruction::IntToChar(..) => {
                    raise!(VmError::TypeMsg("IntToChar is retired: a code becomes its character with |n|".to_string()))
                }
                &Instruction::FloatToIntTrunc(dst, src) => {
                    let v = match rreg!(src) {
                        Value::Float(f) => match num::from_f64(f.trunc()) {
                            Some(n) => n,
                            None => raise!(VmError::CastOverflow { op: "##!" }),
                        },
                        Value::Int(n)   => *n,
                        // `##!` does not take a Char: its code is `#|c|` (D-25).
                        Value::Char(_)  => raise!(VmError::TypeMsg(
                            "##! requires a numeric value, got Char: a character's code is #|c|".to_string())),
                        other => raise!(VmError::TypeMsg(numeric_cast_refusal("##!", other.type_name()))),
                    };
                    wreg!(dst, Value::Int(v));
                }

                // ── String ops ──────────────────────────────────────────────
                &Instruction::ConcatStr(dst, a, b) => {
                    // Onto the left text where it is: only when dst == a, so the
                    // left register is overwritten anyway.
                    let can_reuse = dst == a && a != b;
                    let result = if can_reuse {
                        let left = std::mem::replace(
                            unsafe { self.value_stack.get_unchecked_mut(base + a as usize) },
                            Value::Unit,
                        );
                        match (left, unsafe { self.value_stack.get_unchecked(base + b as usize) }) {
                            // Whatever the right side is: a kind left out copied
                            // the whole text on every append (ZYVM-034).
                            (Value::String(mut l), r) => {
                                match r {
                                    Value::String(r) => l.push_str(r.as_str()),
                                    Value::Char(c) => l.push_str(c.encode_utf8(&mut [0u8; 4])),
                                    r => l.push_str(&self.numeral_repr(r)),
                                }
                                wreg!(dst, Value::String(l));
                                continue;
                            }
                            (l, r) => {
                                let ls = self.numeral_repr(&l);
                                let rs = self.numeral_repr(r);
                                let mut s = String::with_capacity(ls.len() + rs.len());
                                s.push_str(&ls);
                                s.push_str(&rs);
                                s
                            }
                        }
                    } else {
                        match (rreg!(a), rreg!(b)) {
                            (Value::String(l), Value::String(r)) => {
                                let mut s = String::with_capacity(l.len() + r.len());
                                s.push_str(l.as_ref());
                                s.push_str(r.as_ref());
                                s
                            }
                            (Value::String(l), Value::Int(n)) => {
                                let mut s = String::with_capacity(l.len() + 20);
                                s.push_str(l.as_ref());
                                push_numeral_int(&mut s, *n, self.numeral_mode);
                                s
                            }
                            (Value::Int(n), Value::String(r)) => {
                                let mut s = String::with_capacity(20 + r.len());
                                push_numeral_int(&mut s, *n, self.numeral_mode);
                                s.push_str(r.as_ref());
                                s
                            }
                            (Value::String(l), Value::Float(f)) => {
                                let mut s = String::with_capacity(l.len() + 24);
                                s.push_str(l.as_ref());
                                push_numeral_float(&mut s, *f, self.numeral_mode);
                                s
                            }
                            (l, r) => {
                                let ls = self.numeral_repr(l);
                                let rs = self.numeral_repr(r);
                                let mut s = String::with_capacity(ls.len() + rs.len());
                                s.push_str(&ls);
                                s.push_str(&rs);
                                s
                            }
                        }
                    };
                    wreg!(dst, Value::String(ZyStr::new(result)));
                }
                Instruction::ConcatBuild(dst, base_reg, item_regs) => {
                    let (dst, base_reg) = (*dst, *base_reg);
                    // The edit, `a$++ x y`: destination and base are the
                    // receiver's own register, and the items go onto the array
                    // where it is. Building a new one every time made an
                    // accumulation cost the square of its length (GLB-118).
                    if dst == base_reg && matches!(rreg!(base_reg), Value::Array(_)) {
                        let items: Vec<Value> = item_regs.iter().map(|&ir| rreg!(ir).clone()).collect();
                        if let Value::Array(arr) = &mut self.value_stack[base + dst as usize] {
                            zymbol_common::count::make_mut(arr).extend(items);
                        }
                        continue;
                    }
                    // A text too: `s$++ x` and `s = s$++ x` copied the whole text
                    // on every append, where `s = s x` did not (ZYVM-037).
                    if dst == base_reg && matches!(rreg!(base_reg), Value::String(_)) {
                        let mut piece = String::new();
                        for &ir in item_regs {
                            match rreg!(ir) {
                                Value::String(s) => piece.push_str(s.as_str()),
                                v => piece.push_str(&self.numeral_repr(v)),
                            }
                        }
                        if let Value::String(s) = &mut self.value_stack[base + dst as usize] {
                            s.push_str(&piece);
                        }
                        continue;
                    }
                    let base_val = rreg!(base_reg).clone();
                    let result = match base_val {
                        Value::Array(arr) => {
                            let mut new_arr = arr.as_ref().clone();
                            for &ir in item_regs {
                                new_arr.push(rreg!(ir).clone());
                            }
                            Value::Array(Rc::new(new_arr))
                        }
                        Value::String(_) => {
                            let mut s = self.numeral_repr(&base_val);
                            for &ir in item_regs {
                                let part = self.numeral_repr(rreg!(ir));
                                s.push_str(&part);
                            }
                            Value::String(ZyStr::new(s))
                        }
                        // Strict (D2 revoked, 2026-09-20): `$++` builds onto a
                        // string or an array. Anything else was turned into its
                        // display form and built onto, so `5 $++ "a"` answered
                        // `5a` where the tree-walker refuses.
                        other => raise!(VmError::TypeMsg(format!(
                            "$++ requires a string or array as base, got {}",
                            other.type_label()
                        ))),
                    };
                    wreg!(dst, result);
                }
                &Instruction::StrLen(dst, src) => {
                    let n = match rreg!(src) {
                        Value::String(s)      => s.char_len() as i64,  // counted once and kept (PERF-05 b)
                        Value::Array(arr)     => arr.len() as i64,
                        other => raise!(VmError::TypeMsg(format!("cannot get length of {} - only arrays, tuples, and strings have length", other.type_label()))),
                    };
                    wreg!(dst, Value::Int(n));
                }

                &Instruction::StrRepeat(dst, str_reg, n_reg) => {
                    let result = {
                        // The text is repeated where it is, not copied first:
                        // the copy was a second text as large as the first, on
                        // the edge of the memory a doubling text reaches (D-35).
                        let len = match &self.value_stack[base + str_reg as usize] {
                            Value::String(s) => s.as_str().len(),
                            Value::Char(c)   => c.len_utf8(),
                            other => raise!(VmError::TypeMsg(format!("$* requires a string or char, got {}", other.type_label()))),
                        };
                        let n = match &self.value_stack[base + n_reg as usize] {
                            Value::Int(n) if *n >= 0 => *n as usize,
                            // A count that IS an Int and is negative is the
                            // other message, as in the tree-walker.
                            Value::Int(n) => raise!(VmError::IndexMsg(format!(
                                "$* repetition count must be non-negative, got {}", n))),
                            other => raise!(VmError::TypeMsg(format!(
                                "$* repetition count must be an integer, got {}", other.type_label()))),
                        };
                        // Known before anything is built: a `##Memory`, not an
                        // abort (D-35). Past usize is past any memory too.
                        if let Err(m) = zymbol_common::memory::admit(len.saturating_mul(n)) {
                            raise!(VmError::Generic(m));
                        }
                        match &self.value_stack[base + str_reg as usize] {
                            Value::String(s) => s.as_str().repeat(n),
                            Value::Char(c)   => {
                                let mut buf = [0u8; 4];
                                (*c.encode_utf8(&mut buf)).repeat(n)
                            }
                            _ => unreachable!("checked above"),
                        }
                    };
                    wreg!(dst, Value::String(ZyStr::new(result)));
                }

                // ── Comparison ──────────────────────────────────────────────
                &Instruction::CmpEq(dst, a, b) => { let r = cmp_direct(rreg!(a), rreg!(b)); wreg!(dst, Value::Bool(r == 0)); }
                &Instruction::CmpNe(dst, a, b) => { let r = cmp_direct(rreg!(a), rreg!(b)); wreg!(dst, Value::Bool(r != 0)); }
                &Instruction::CmpLt(dst, a, b) => { let r = ord_or_raise!(a, b, "<"); wreg!(dst, Value::Bool(ord_lt(r))); }
                &Instruction::CmpLe(dst, a, b) => { let r = ord_or_raise!(a, b, "<="); wreg!(dst, Value::Bool(ord_le(r))); }
                &Instruction::CmpGt(dst, a, b) => { let r = ord_or_raise!(a, b, ">"); wreg!(dst, Value::Bool(ord_gt(r))); }
                &Instruction::CmpGe(dst, a, b) => { let r = ord_or_raise!(a, b, ">="); wreg!(dst, Value::Bool(ord_ge(r))); }

                // ── Logical ─────────────────────────────────────────────────
                // ZYVM-001: these read both operands through `is_truthy()`, so
                // `7 && 3` answered `#1` here and was refused by the tree-walker
                // — while the semantic analyser the two engines SHARE had
                // already warned in both. There is no truthiness in Zymbol
                // (the loop specifier settled it in v0.0.9), so a non-Bool
                // operand is refused, with the tree-walker's words.
                &Instruction::And(dst, a, b) => { let (va, vb) = rb2!(a, b, "AND"); wreg!(dst, Value::Bool(va && vb)); }
                &Instruction::Or (dst, a, b) => { let (va, vb) = rb2!(a, b, "OR");  wreg!(dst, Value::Bool(va || vb)); }
                // `!` takes a Bool and nothing else: `!7` is refused, not
                // coerced — there is no truthiness (GUIDE § Logical, GLB-019 A).
                &Instruction::Not(dst, src)  => {
                    let v = match rreg!(src) {
                        Value::Bool(b) => *b,
                        // A wrong TYPE is a `##Type` (D1; GLB-091).
                        other => raise!(VmError::TypeMsg(format!(
                            "logical NOT requires boolean operand, got {}", other.type_name()))),
                    };
                    wreg!(dst, Value::Bool(!v));
                }
                &Instruction::IsInt(dst, src) => { let v = matches!(rreg!(src), Value::Int(_)); wreg!(dst, Value::Bool(v)); }
                &Instruction::AsLoopCond(dst, src) => {
                    match rreg!(src) {
                        &Value::Bool(b) => wreg!(dst, Value::Bool(b)),
                        other => {
                            let got = other.type_word();
                            raise!(VmError::Generic(format!(
                                "loop expects a count or a condition, got {got}"
                            )))
                        }
                    }
                }

                // ── Control flow ────────────────────────────────────────────
                &Instruction::Jump(label) => {
                    if (label as usize) < ip { memory_check!(); }
                    ip = label as usize;
                }
                &Instruction::JumpIf(cond, label) => {
                    if rreg!(cond).is_truthy() {
                        if (label as usize) < ip { memory_check!(); }
                        ip = label as usize;
                    }
                }
                &Instruction::JumpIfNot(cond, label) => {
                    if !rreg!(cond).is_truthy() {
                        if (label as usize) < ip { memory_check!(); }
                        ip = label as usize;
                    }
                }
                &Instruction::IterStep(idx, len, body) => {
                    // Both Ints: a counter from `LoadInt` and a length from
                    // `StrLen`/`ArrayLen`.
                    if let (Value::Int(i), Value::Int(n)) = (rreg!(idx), rreg!(len)) {
                        let next = *i + 1;
                        if next <= *n {
                            wreg!(idx, Value::Int(next));
                            memory_check!();
                            ip = body as usize;
                        }
                    }
                }
                &Instruction::RangeStep(cnt, end, step, fwd, body) => {
                    // The bounds are Ints and the step a positive Int: the
                    // compiler or `LoopBoundsCheck`/`LoopStepCheck` saw to it.
                    let (c, e, s) = match (rreg!(cnt), rreg!(end), rreg!(step)) {
                        (Value::Int(c), Value::Int(e), Value::Int(s)) => (*c, *e, *s),
                        _ => raise!(VmError::TypeMsg(format!(
                            "range bounds must be integers, got {} and {}",
                            rreg!(cnt).type_label(), rreg!(end).type_label()
                        ))),
                    };
                    // A step that leaves an i64 has left the range too.
                    let again = if matches!(rreg!(fwd), Value::Bool(true)) {
                        c.checked_add(s).filter(|next| *next <= e)
                    } else {
                        c.checked_sub(s).filter(|next| *next >= e)
                    };
                    if let Some(next) = again {
                        wreg!(cnt, Value::Int(next));
                        memory_check!();
                        ip = body as usize;
                    }
                }
                // `?` and `_?`: a Bool and nothing else (GLB-121). A wrong
                // TYPE is a `##Type` (D1).
                &Instruction::JumpIfNotCond(cond, label) => {
                    match rreg!(cond) {
                        Value::Bool(true)  => {}
                        Value::Bool(false) => { ip = label as usize; }
                        other => raise!(VmError::TypeMsg(format!(
                            "a condition must be a Bool, got {}", other.type_name()))),
                    }
                }

                // ── Functions ───────────────────────────────────────────────
                Instruction::Call(dst, func_idx, arg_regs) => {
                    let (dst, func_idx) = (*dst, *func_idx);
                    if func_idx as usize >= program.functions.len() {
                        raise!(VmError::UndefinedFunction(func_idx));
                    }
                    let num_regs = program.functions[func_idx as usize].num_registers as usize;
                    let _num_args = arg_regs.len();

                    // At most MAX_ACTIVE_CALLS at once, the same number in
                    // the three engines (D7, GLB-133); `frame_stack` holds
                    // `<main>` too. Before anything is touched. No stack check
                    // here: this call pushes a frame on the heap and does not
                    // recurse in Rust — reading the thread's stack on every
                    // call cost ~8 % of a loop of small calls (2026-10-17).
                    if self.frame_stack.len() > zymbol_common::depth::MAX_ACTIVE_CALLS {
                        raise!(VmError::Generic(zymbol_common::depth::exceeded_message()));
                    }
                    memory_check!();

                    // Save current IP to caller frame before pushing callee
                    self.frame_stack.last_mut().unwrap().ip = ip as u32;

                    let new_base = self.value_stack.len();
                    // Extend flat stack with Unit (single vectorizable loop), then
                    // overwrite the arg slots with the actual arg values via unsafe
                    // indexed write (no bounds check, no double capacity check).
                    grow_regs(&mut self.value_stack, new_base + num_regs);

                    // Copy args from caller into callee arg registers
                    for (i, &reg) in arg_regs.iter().enumerate() {
                        let val = unsafe { self.value_stack.get_unchecked(base + reg as usize).clone() };
                        // The slot holds the Unit `resize_with` just put there:
                        // written over, not assigned — an assignment dropped the
                        // Unit through an out-of-line `drop_glue` call per
                        // argument (2026-10-17).
                        unsafe { std::ptr::write(self.value_stack.get_unchecked_mut(new_base + i), val); }
                    }

                    self.forget_destroyed_from(new_base);
                    // Taken only when there is one: `mem::take` built and
                    // dropped an empty `Vec` on every call (2026-10-17).
                    let writeback = if self.pending_output_writeback.is_empty() {
                        None
                    } else {
                        let wb = mem::take(&mut self.pending_output_writeback);
                        // An output argument is LENT to its parameter (GLB-117):
                        // the copy above made two owners of the collection for
                        // as long as the call lasts, and the first edit inside
                        // the function copied all of it. The caller's register
                        // lets go, after every argument has been read —
                        // `g(d<~, d)` still hands the second one what `d` held.
                        // It gets the value back when the frame returns or is
                        // unwound.
                        for &(_, caller_reg) in &wb {
                            put_reg(&mut self.value_stack[base + caller_reg as usize], Value::Unit);
                        }
                        Some(Box::new(wb))
                    };
                    zymbol_common::count::call();
                    push_frame(&mut self.frame_stack, FrameInfo {
                        base: new_base as u32,
                        ip: 0,
                        chunk_idx: func_idx,
                        return_reg: dst,
                        catch_ip: u32::MAX,
                        error: None,
                        writeback,
                    });

                    base = new_base;
                    ip = 0;
                    chunk_idx = func_idx as usize;
                    chunk_ref = get_chunk(program, chunk_idx);
                }

                // TailCall: reuse current frame — no push/pop, no heap alloc
                Instruction::TailCall(func_idx, arg_regs) => {
                    let func_idx = *func_idx;
                    if func_idx as usize >= program.functions.len() {
                        raise!(VmError::UndefinedFunction(func_idx));
                    }
                    let num_regs = program.functions[func_idx as usize].num_registers as usize;

                    // Stage args into tco_buf (move to avoid aliasing). The
                    // three steps below are `Call`'s: an inline push, a frame
                    // let go of with `put_reg` — what owns memory is dropped,
                    // a scalar is not, where an assignment ran the drop glue
                    // on every register — and the arguments written over the
                    // `Unit`s; in `tak` this arm was ~13 % of the run
                    // (2026-10-17).
                    let tco_buf = &mut self.tco_buf;
                    tco_buf.clear();
                    for &reg in arg_regs.iter() {
                        let v = mem::replace(
                            unsafe { self.value_stack.get_unchecked_mut(base + reg as usize) },
                            Value::Unit,
                        );
                        push_in_capacity(tco_buf, v);
                    }

                    // Extend value_stack if callee needs more registers than we have
                    let current_size = self.value_stack.len() - base;
                    if num_regs > current_size {
                        grow_regs(&mut self.value_stack, base + num_regs);
                    }

                    // Zero all registers [base..base+num_regs]
                    for v in &mut self.value_stack[base..base + num_regs] {
                        put_reg(v, Value::Unit);
                    }

                    // Write staged args into callee registers. There are as
                    // many as the callee has parameters, and a frame never has
                    // fewer registers than that (ZYVM-030).
                    let n_args = self.tco_buf.len();
                    debug_assert!(n_args <= num_regs);
                    for i in 0..n_args {
                        // SAFETY: each staged value is read once and the length
                        // set to 0 after, so none is dropped twice; the slot it
                        // goes to is inside the frame and holds a `Unit`.
                        unsafe {
                            let v = std::ptr::read(self.tco_buf.as_ptr().add(i));
                            std::ptr::write(self.value_stack.get_unchecked_mut(base + i), v);
                        }
                    }
                    unsafe { self.tco_buf.set_len(0); }

                    // Update frame metadata (same base, new chunk). The compiler
                    // never emits a tail call inside a `!?`, so there is no
                    // handler here to keep.
                    let frame = self.frame_stack.last_mut().unwrap();
                    frame.chunk_idx = func_idx;
                    frame.catch_ip = u32::MAX;

                    ip = 0;
                    chunk_idx = func_idx as usize;
                    chunk_ref = get_chunk(program, chunk_idx);
                }

                &Instruction::Return(src) => {
                    // Pop callee frame first to access writeback info
                    let frame = self.frame_stack.pop().unwrap();
                    let return_reg = frame.return_reg;

                    // Collect output writeback values BEFORE mem::replace so that if
                    // the return register overlaps with an output param register (e.g.
                    // `c<~` returned via `<~ c`), we capture the live value, not Unit.
                    let wb_pending = frame.writeback.map(|wb| {
                        wb.iter().map(|&(param_idx, caller_reg)| {
                            (caller_reg, unsafe { self.value_stack.get_unchecked(base + param_idx).clone() })
                        }).collect::<Vec<_>>()
                    });
                    // Moved out and dropped only when there is one: letting the
                    // frame go out of scope called the drop glue of an empty
                    // `Option<Box<_>>`, out of line, on every return (2026-10-17).
                    if let Some(err) = frame.error { drop(err); }

                    // Take the return value (zeroes out callee register — OK since
                    // writeback was already collected above)
                    let result = mem::replace(
                        unsafe { self.value_stack.get_unchecked_mut(base + src as usize) },
                        Value::Unit,
                    );

                    if self.frame_stack.is_empty() {
                        // A `$!!` that carries an error out of the top level ends
                        // the program saying which error it was, as a runtime
                        // error — `run` locates it at this Return, compiled from
                        // the `$!!` statement's line (ZYJS-027, decided
                        // 2026-09-16). It used to end with status 1 and nothing.
                        if let Value::Error(e) = &result {
                            return Err(VmError::Generic(e.as_ref().to_string()));
                        }
                        // GAP-ZYB-006: a `<~` that reaches the top level ends
                        // the program, and its value is the exit status. The
                        // stop was already here — only the value was being
                        // dropped on the floor.
                        self.exit_code = Some(match &result {
                            Value::Int(n) => *n,
                            Value::Unit => 0,
                            // The analyzer rejects a non-integer before this
                            // runs; if one arrives anyway, "something went
                            // wrong" beats inventing a number.
                            _ => 1,
                        });
                        return Ok(Value::Unit);
                    }

                    // The frame a higher-order operator pushed has returned.
                    if self.frame_stack.len() == floor {
                        truncate_regs(&mut self.value_stack, base);
                        return Ok(result);
                    }

                    // Truncate value_stack: remove callee's registers
                    truncate_regs(&mut self.value_stack, base);

                    // Restore caller context — single last() access
                    let caller = self.frame_stack.last().unwrap();
                    base = caller.base as usize;
                    ip = caller.ip as usize;
                    chunk_idx = caller.chunk_idx as usize;
                    chunk_ref = get_chunk(program, chunk_idx);

                    // Write return value into caller
                    // `put_reg`, as every other register write: the value it
                    // replaces is dropped only if it owns memory.
                    put_reg(unsafe { self.value_stack.get_unchecked_mut(base + return_reg as usize) }, result);

                    // Apply output param writeback (rare path)
                    if let Some(wbs) = wb_pending {
                        for (caller_reg, val) in wbs {
                            unsafe { *self.value_stack.get_unchecked_mut(base + caller_reg as usize) = val; }
                        }
                    }
                }

                // ── I/O ─────────────────────────────────────────────────────
                &Instruction::Print(reg) if self.tui_captured > 0 => {
                    // Inside `>>|` on a terminal that draws it: --keys (D11), or
                    // the native one, which keeps a frame (GAP-ZYE-015).
                    let s = self.numeral_repr(&self.value_stack[base + reg as usize]);
                    self.terminal.write(&s);
                }
                &Instruction::Print(reg) => {
                    let mode = self.numeral_mode;
                    match &self.value_stack[base + reg as usize] {
                        Value::String(s)  => write!(self.output, "{}", s)?,
                        Value::Int(n)     => write!(self.output, "{}", numeral_int(*n, mode))?,
                        Value::Float(f)   => write!(self.output, "{}", numeral_float(*f, mode))?,
                        Value::Bool(b)    => write!(self.output, "{}", numeral_bool(*b, mode))?,
                        Value::Char(c)    => write!(self.output, "{}", c)?,
                        Value::Unit       => {},
                        // Arrays and tuples render their elements in the active
                        // script too (Display would hand back ASCII digits).
                        other             => write!(self.output, "{}", other.to_display_in(mode))?,
                    }
                }
                Instruction::PrintNewline if self.tui_captured > 0 => {
                    self.terminal.newline();
                }
                Instruction::PrintNewline => {
                    writeln!(self.output)?;
                }
                &Instruction::SetNumeralMode(base_cp) => {
                    self.numeral_mode = base_cp;
                }

                // ── Arrays ───────────────────────────────────────────────────
                &Instruction::NewArray(dst) => {
                    wreg!(dst, Value::Array(Rc::new(Items::new())));
                }
                &Instruction::ArrayPush(arr_reg, val_reg) => {
                    let val = unsafe { self.value_stack.get_unchecked(base + val_reg as usize).clone() };
                    match (unsafe { self.value_stack.get_unchecked_mut(base + arr_reg as usize) }, &val) {
                        (Value::Array(rc_arr), _) => zymbol_common::count::make_mut(rc_arr).push(val),
                        (Value::Tuple(rc_tup), _) => zymbol_common::count::make_mut(rc_tup).push(val),
                        // $+ on string: d $+ s → string concatenation, in the
                        // text's own buffer when nothing else holds it. Cloning
                        // it here meant something always did, and every append
                        // copied the whole text (ZYVM-035).
                        (Value::String(s), Value::String(r)) => s.push_str(r.as_str()),
                        (Value::String(s), Value::Char(c)) => s.push_str(c.encode_utf8(&mut [0u8; 4])),
                        (other, val) => {
                            let refusal = append_refusal(other, val);
                            raise!(refusal.expect("what takes an append is above"));
                        }
                    }
                }
                &Instruction::ArrayGet(dst, arr_reg, idx_reg) => {
                    match vm_index_get(rreg!(arr_reg), rreg!(idx_reg)) {
                        Ok(v) => wreg!(dst, v),
                        Err(e) => raise!(e),
                    }
                }
                &Instruction::DeepSet(dst, path_reg, val_reg) => {
                    let val = rreg!(val_reg).clone();
                    let path = match rreg!(path_reg) {
                        Value::Array(p) => p.clone(),
                        other => raise!(VmError::TypeError { expected: "Array", got: other.type_name().to_string() }),
                    };
                    // In place, and atomic: a failure leaves the register as it was.
                    if let Err(e) = vm_deep_set_in(
                        &mut self.value_stack[base + dst as usize], &path, val, path.len() == 1,
                    ) {
                        raise!(e);
                    }
                    self.detached_at = None;
                }
                // A path of one step (2026-10-17): `DeepSet` and
                // `DeepSetInPlace` word for word, with the step borrowed as a
                // one-element slice instead of an array built for it.
                &Instruction::SetOne(dst, step_reg, val_reg) => {
                    let val = rreg!(val_reg).clone();
                    let step = rreg!(step_reg).clone();
                    if let Err(e) = vm_deep_set_in(
                        &mut self.value_stack[base + dst as usize], std::slice::from_ref(&step), val, true,
                    ) {
                        raise!(e);
                    }
                    self.detached_at = None;
                }
                &Instruction::SetOneInPlace(dst, step_reg, val_reg, name_idx) => {
                    let val = rreg!(val_reg).clone();
                    let step = rreg!(step_reg).clone();
                    if let Value::Tuple(_) = &self.value_stack[base + dst as usize] {
                        let name = self.string_rcs[name_idx as usize].as_str();
                        raise!(VmError::Generic(tuple_immutable_msg(name)));
                    }
                    if let Err(e) = vm_deep_set_in(
                        &mut self.value_stack[base + dst as usize], std::slice::from_ref(&step), val, true,
                    ) {
                        raise!(e);
                    }
                    self.detached_at = None;
                }
                &Instruction::IterPairs(dst, src) => {
                    let val = match &self.value_stack[base + src as usize] {
                        Value::NamedTuple(nt) => Value::Array(Rc::new(
                            nt.iter()
                                .map(|(k, v)| Value::Tuple(Rc::new(Items::from(vec![
                                    Value::String(ZyStr::new(k.clone())), v.clone(),
                                ]))))
                                .collect::<Items<_>>(),
                        )),
                        Value::String(s) => Value::Array(Rc::new(
                            Items::from(s.chars().map(Value::Char).collect::<Vec<_>>()),
                        )),
                        Value::Array(arr) => Value::Array(arr.clone()),
                        Value::Tuple(t) => Value::Tuple(t.clone()),
                        other => raise!(VmError::TypeMsg(format!("can only iterate over ranges, arrays, strings, tuples and dictionaries, got {}", other.type_label()))),
                    };
                    wreg!(dst, val);
                }
                &Instruction::AssertMutable(reg, name_idx) => {
                    if let Value::Tuple(_) = rreg!(reg) {
                        let name = self.string_rcs[name_idx as usize].as_str();
                        raise!(VmError::Generic(tuple_immutable_msg(name)));
                    }
                }
                &Instruction::DeepSetInPlace(dst, path_reg, val_reg, name_idx) => {
                    let val = rreg!(val_reg).clone();
                    let path = match rreg!(path_reg) {
                        Value::Array(p) => p.clone(),
                        other => raise!(VmError::TypeError { expected: "Array", got: other.type_name().to_string() }),
                    };
                    if let Value::Tuple(_) = &self.value_stack[base + dst as usize] {
                        let name = self.string_rcs[name_idx as usize].as_str();
                        raise!(VmError::Generic(tuple_immutable_msg(name)));
                    }
                    if let Err(e) = vm_deep_set_in(
                        &mut self.value_stack[base + dst as usize], &path, val, path.len() == 1,
                    ) {
                        raise!(e);
                    }
                    self.detached_at = None;
                }
                &Instruction::ArraySet(arr_reg, idx_reg, val_reg) => {
                    let val = rreg!(val_reg).clone();
                    let idx_val = rreg!(idx_reg).clone();
                    match &mut self.value_stack[base + arr_reg as usize] {
                        Value::Array(rc_arr) => {
                            let idx = match idx_val {
                                Value::Int(n) => n,
                                other => raise!(VmError::TypeMsg(format!("array update index must be an integer, got {}", other.type_label()))),
                            };
                            let arr = zymbol_common::count::make_mut(rc_arr);
                            let i = if idx == 0 { raise!(VmError::IndexZero);
                            } else if idx < 0 { arr.len() as i64 + idx } else { idx - 1 };
                            if i < 0 || i as usize >= arr.len() {
                                raise!(VmError::IndexOutOfBounds { index: idx, length: arr.len() , container: "array" });
                            }
                            arr[i as usize] = val;
                        }
                        Value::NamedTuple(rc_fields) => {
                            let fields = zymbol_common::count::make_mut_dict(rc_fields);
                            match idx_val {
                                // A positional WRITE corrupts data rather than
                                // returning the wrong value: strictly worse than
                                // the positional read decision 11 withdrew.
                                Value::Int(_) => {
                                    let first = fields.first().map(|(k, _)| k.clone());
                                    raise!(VmError::TypeMsg(dict_not_positional(
                                        "d[n]$~ value", first.as_deref())));
                                }
                                #[allow(unreachable_patterns)]
                                Value::Int(idx) => {
                                    let i = if idx == 0 { raise!(VmError::IndexZero);
                                    } else if idx < 0 { fields.len() as i64 + idx } else { idx - 1 };
                                    if i < 0 || i as usize >= fields.len() {
                                        raise!(VmError::IndexOutOfBounds { index: idx, length: fields.len() , container: "named tuple" });
                                    }
                                    fields[i as usize] = val;
                                }
                                Value::String(name) => {
                                    // By hash (GLB-132). A key that is there keeps
                                    // its place; one that is not gets added last.
                                    if let Some(f) = fields.get_mut(name.as_str()) {
                                        *f = val;
                                    } else {
                                        fields.insert(name.as_str().to_string(), val);
                                    }
                                }
                                other => raise!(VmError::TypeMsg(format!("named tuple update index must be an integer or field name (string), got {}", other.type_label()))),
                            }
                        }
                        other => raise!(VmError::TypeError { expected: "Array", got: other.type_name().to_string() }),
                    }
                }
                &Instruction::ArrayLen(dst, src) => {
                    match vm_len(rreg!(src)) {
                        Ok(v) => wreg!(dst, v),
                        Err(e) => raise!(e),
                    }
                }
                &Instruction::ArrayRemove(arr_reg, idx_reg) => {
                    // In a dictionary the ADDRESS is the key, so `$-[…]` — which
                    // already means "remove by address" for the array — is the
                    // same operator with the same sense (decision 9). Checked
                    // before the index is read as an Int.
                    if let (Value::NamedTuple(fields), Value::String(key)) =
                        (&self.value_stack[base + arr_reg as usize], rreg!(idx_reg))
                    {
                        let key = key.as_str().to_string();
                        if !fields.contains_key(&key) {
                            let available: Vec<String> = fields.keys().cloned().collect();
                            raise!(VmError::KeyMsg(missing_key_msg(&key, &available)));
                        }
                        // In place, and only once the key is known to be there:
                        // it cloned the whole dictionary to remove one key
                        // (GLB-132). `shift_remove`, so the rest keep their order.
                        if let Value::NamedTuple(rc) = &mut self.value_stack[base + arr_reg as usize] {
                            zymbol_common::count::make_mut_dict(rc).shift_remove(&key);
                        }
                        continue;
                    }
                    let idx = match self.as_int_for(idx_reg, "remove index") { Ok(v) => v, Err(e) => raise!(e) };
                    // Validated against the value where it is, and touched only
                    // once nothing can fail: a refused removal leaves the
                    // register as it was. It used to take the value out first and
                    // raise with it already dropped, harmless only while every
                    // removal ran on a copy (ZYVM-013).
                    let len = match &self.value_stack[base + arr_reg as usize] {
                        Value::Array(a) => a.len(),
                        Value::Tuple(t) => t.len(),
                        Value::String(s) => s.char_len(),
                        Value::NamedTuple(rc_fields) => {
                            let first = rc_fields.first().map(|(k, _)| k.clone());
                            raise!(VmError::TypeMsg(dict_not_positional("d$-[n]", first.as_deref())));
                        }
                        other => raise!(VmError::TypeMsg(format!("cannot remove from {} - only arrays, tuples, and strings support $-[i]", other.type_label()))),
                    };
                    if idx == 0 { raise!(VmError::IndexZero); }
                    let i = if idx < 0 { len as i64 + idx } else { idx - 1 };
                    if i < 0 || i as usize >= len {
                        let msg = match &self.value_stack[base + arr_reg as usize] {
                            Value::Array(_) => format!("index out of bounds: index {} for array of length {}", idx, len),
                            Value::Tuple(_) => format!("index out of bounds: index {} for tuple of length {}", idx, len),
                            _ => format!("index out of bounds: index {} for string of length {}", idx, len),
                        };
                        raise!(VmError::IndexMsg(msg));
                    }
                    let i = i as usize;
                    match &mut self.value_stack[base + arr_reg as usize] {
                        Value::Array(rc_arr) => { zymbol_common::count::make_mut(rc_arr).remove(i); }
                        Value::Tuple(rc_tup) => { zymbol_common::count::make_mut(rc_tup).remove(i); }
                        Value::String(st) => st.remove_chars(i, i + 1),
                        _ => unreachable!("refused above"),
                    }
                }

                &Instruction::ArrayRemoveValue(arr_reg, val_reg) => {
                    let val = rreg!(val_reg).clone();
                    match self.value_stack[base + arr_reg as usize].clone() {
                        Value::Array(rc_arr) => {
                            let mut arr = rc_arr.as_ref().clone();
                            if let Some(pos) = arr.iter().position(|v| v.equals(&val)) {
                                arr.remove(pos);
                            }
                            self.value_stack[base + arr_reg as usize] = Value::Array(Rc::new(arr));
                        }
                        Value::String(rc_s) => {
                            let result = match &val {
                                Value::Char(c) => {
                                    let chars: Vec<char> = rc_s.chars().collect();
                                    if let Some(pos) = chars.iter().position(|ch| ch == c) {
                                        let mut out = chars; out.remove(pos); out.iter().collect()
                                    } else { rc_s.to_string() }
                                }
                                Value::String(p) => {
                                    let s = rc_s.as_str();
                                    let pc: Vec<char> = p.chars().collect();
                                    let sc: Vec<char> = s.chars().collect();
                                    // A pattern longer than the text is not in it (BUG-VMJS-002).
                                    if pc.is_empty() || pc.len() > sc.len() { s.to_string() } else {
                                        let mut found = false;
                                        let mut out = sc.clone();
                                        for i in 0..=sc.len() - pc.len() {
                                            if sc[i..i+pc.len()] == pc[..] {
                                                out.drain(i..i+pc.len()); found = true; break;
                                            }
                                        }
                                        let _ = found; out.iter().collect()
                                    }
                                }
                                _ => raise!(VmError::TypeMsg(format!("$- on string requires char or string value, got {}", val.type_label()))),
                            };
                            self.value_stack[base + arr_reg as usize] = Value::String(ZyStr::new(result));
                        }
                        // A dictionary, by value: the first entry that holds
                        // it, as in an array (COLLECTIONS.md; ZYVM-017).
                        Value::NamedTuple(mut rc_fields) => {
                            if let Some(pos) = rc_fields.iter().position(|(_, v)| v.equals(&val)) {
                                zymbol_common::count::make_mut_dict(&mut rc_fields).shift_remove_index(pos);
                            }
                            self.value_stack[base + arr_reg as usize] = Value::NamedTuple(rc_fields);
                        }
                        other => raise!(VmError::TypeMsg(format!("$- requires an array, tuple, or string, got {}", other.type_label()))),
                    }
                }

                &Instruction::ArrayRemoveAll(arr_reg, val_reg) => {
                    let val = rreg!(val_reg).clone();
                    match self.value_stack[base + arr_reg as usize].clone() {
                        Value::Array(rc_arr) => {
                            let arr: Vec<Value> = rc_arr.as_ref().iter().filter(|v| !v.equals(&val)).cloned().collect();
                            self.value_stack[base + arr_reg as usize] = Value::Array(Rc::new(Items::from(arr)));
                        }
                        Value::Tuple(rc_tup) => {
                            let tup: Vec<Value> = rc_tup.as_ref().iter().filter(|v| !v.equals(&val)).cloned().collect();
                            self.value_stack[base + arr_reg as usize] = Value::Tuple(Rc::new(Items::from(tup)));
                        }
                        Value::String(rc_s) => {
                            let result = match &val {
                                Value::Char(c) => rc_s.chars().filter(|ch| ch != c).collect(),
                                Value::String(p) => {
                                    if p.is_empty() { rc_s.to_string() }
                                    else { rc_s.replace(p.as_str(), "") }
                                }
                                _ => raise!(VmError::TypeMsg(format!("$-- on string requires char or string value, got {}", val.type_label()))),
                            };
                            self.value_stack[base + arr_reg as usize] = Value::String(ZyStr::new(result));
                        }
                        Value::NamedTuple(rc_fields) => {
                            let fields: zymbol_common::Dict<Value> = rc_fields.iter()
                                .filter(|(_, v)| !v.equals(&val))
                                .map(|(k, v)| (k.clone(), v.clone()))
                                .collect();
                            self.value_stack[base + arr_reg as usize] = Value::NamedTuple(Rc::new(fields));
                        }
                        other => raise!(VmError::TypeMsg(format!("$-- requires an array, tuple, or string, got {}", other.type_label()))),
                    }
                }

                &Instruction::ArrayInsert(arr_reg, idx_reg, val_reg) => {
                    let idx = match rreg!(idx_reg) {
                        Value::Int(n) => *n,
                        other => raise!(VmError::TypeMsg(format!(
                            "$+[i] index must be an integer, got {}", other.type_label()))),
                    };
                    // The tree-walker's words for a position below 1 (P4-3 E4,
                    // decided 2026-09-26); the bounds check below keeps the end.
                    if idx <= 0 {
                        raise!(VmError::IndexMsg(format!(
                            "$+[i] index must be positive (1-based, use 1 to insert at the beginning), got {}", idx)));
                    }
                    let val = rreg!(val_reg).clone();
                    // In place: the register is the only owner of an array a
                    // statement edits, so its tail moves by one and nothing is
                    // copied. It cloned the whole array into a new one on every
                    // insertion (BUG-ZYE-014). Checked before it is touched.
                    let i = (idx - 1) as usize;
                    match &mut self.value_stack[base + arr_reg as usize] {
                        Value::Array(rc_arr) => {
                            if i > rc_arr.len() {
                                raise!(VmError::IndexMsg(format!("$+[{}] index out of bounds for array of length {}", idx, rc_arr.len())));
                            }
                            zymbol_common::count::make_mut(rc_arr).insert(i, val);
                        }
                        Value::Tuple(rc_tup) => {
                            if i > rc_tup.len() {
                                raise!(VmError::IndexMsg(format!("$+[{}] index out of bounds for tuple of length {}", idx, rc_tup.len())));
                            }
                            zymbol_common::count::make_mut(rc_tup).insert(i, val);
                        }
                        // Where it is, as the array: it went through a list of
                        // every character, and a text put in one character at a
                        // time cost its own length for each of them too.
                        Value::String(st) => {
                            if i > st.char_len() {
                                raise!(VmError::IndexMsg(format!("$+[{}] index out of bounds for string of length {}", idx, st.char_len())));
                            }
                            match val {
                                Value::Char(c) => st.insert_str(i, c.encode_utf8(&mut [0u8; 4])),
                                Value::String(ref ins) => st.insert_str(i, ins.as_str()),
                                _ => raise!(VmError::TypeMsg(format!("$+[i] on string requires char or string element, got {}", val.type_label()))),
                            }
                        }
                        // Same reason as `$+`: a dictionary has no field name
                        // to give what is inserted.
                        Value::NamedTuple(_) => raise!(VmError::TypeMsg(
                            "$+[i] is not supported on named tuples — no field name available".to_string())),
                        other => raise!(VmError::TypeMsg(format!("$+[i] requires an array, tuple, or string, got {}", other.type_label()))),
                    }
                }

                &Instruction::ArrayRemoveRange(arr_reg, lo_reg) => {
                    // hi_reg = lo_reg + 1 by compiler convention
                    let lo_raw = match self.as_int_for(lo_reg, "$-[..] start") { Ok(v) => v, Err(e) => raise!(e) };
                    let hi_raw = match self.as_int_for(lo_reg + 1, "$-[..] end") { Ok(v) => v, Err(e) => raise!(e) };
                    // Strict (D2 revoked, 2026-09-20): the bounds are checked
                    // against the collection instead of being clamped and then
                    // silently skipped. `[1, 2]$-[1..9]` left the array
                    // untouched and said nothing, and `$-[0..2]` emptied it,
                    // because a 0 came through `.max(0)` as a valid start.
                    // Refused here in the tree-walker's words.
                    if lo_raw <= 0 && lo_raw != 0 {
                        raise!(VmError::IndexMsg(format!(
                            "$-[start..] start must be positive (1-based), got {}", lo_raw)));
                    }
                    if lo_raw == 0 {
                        raise!(VmError::IndexMsg(
                            "$-[start..] start must be positive (1-based), got 0".to_string()));
                    }
                    if hi_raw <= 0 {
                        raise!(VmError::IndexMsg(format!(
                            "$-[..end] end must be positive (1-based), got {}", hi_raw)));
                    }
                    let len_of = match &self.value_stack[base + arr_reg as usize] {
                        Value::Array(a) => Some(a.len()),
                        Value::Tuple(t) => Some(t.len()),
                        Value::String(st) => Some(st.chars().count()),
                        _ => None,
                    };
                    let (lo, hi) = match len_of {
                        Some(n) => match range_bounds(lo_raw, hi_raw, n, RangeUse::Remove) {
                            Ok(v) => v,
                            Err(e) => raise!(e),
                        },
                        None => (0usize, 0usize),
                    };
                    // In place, as `$+[i]` (BUG-ZYE-014): it cloned the whole
                    // array to close the gap.
                    if let Err(e) = remove_run_in(&mut self.value_stack[base + arr_reg as usize], lo, hi) {
                        raise!(e);
                    }
                }
                &Instruction::ArrayRemoveCount(arr_reg, lo_reg) => {
                    // count_reg = lo_reg + 1 by compiler convention. The count
                    // arrives as a count: folding it into an end lost it, so
                    // `$-[1:-1]` was reported as an end of -1 and `$-[1:0]` was
                    // refused where it asks to remove nothing. The tree-walker's
                    // words, on the tree-walker's boundaries.
                    let lo_raw = match self.as_int_for(lo_reg, "$-[..] start") { Ok(v) => v, Err(e) => raise!(e) };
                    let n = match self.as_int_for(lo_reg + 1, "$-[..] count") { Ok(v) => v, Err(e) => raise!(e) };
                    if lo_raw <= 0 {
                        raise!(VmError::IndexMsg(format!(
                            "$-[start..] start must be positive (1-based), got {}", lo_raw)));
                    }
                    if n < 0 {
                        raise!(VmError::IndexMsg(format!(
                            "$-[..] count must be non-negative, got {}", n)));
                    }
                    let len_of = match &self.value_stack[base + arr_reg as usize] {
                        Value::Array(a) => Some(a.len()),
                        Value::Tuple(t) => Some(t.len()),
                        Value::String(st) => Some(st.chars().count()),
                        _ => None,
                    };
                    let (lo, hi) = match len_of {
                        Some(len) => {
                            let start = lo_raw - 1;
                            let end = start.saturating_add(n);
                            if start > len as i64 || end > len as i64 {
                                raise!(VmError::IndexMsg(format!(
                                    "$-[{}:{}] out of bounds for collection of length {}", lo_raw, n, len)));
                            }
                            (start as usize, end as usize)
                        }
                        None => (0usize, 0usize),
                    };
                    if let Err(e) = remove_run_in(&mut self.value_stack[base + arr_reg as usize], lo, hi) {
                        raise!(e);
                    }
                }

                // ── Pattern match ────────────────────────────────────────────
                &Instruction::MatchInt(reg, val, label) => {
                    let v = match self.as_int(reg) { Ok(v) => v, Err(e) => raise!(e) };
                    if v == val { ip = label as usize; }
                }
                &Instruction::MatchRange(reg, lo, hi, label) => {
                    // A range pattern matches numbers; anything else is the
                    // tree-walker's `range pattern type mismatch` (step 3.5b).
                    let v = match rreg!(reg) {
                        Value::Int(n) => *n,
                        _ => raise!(VmError::TypeMsg("range pattern type mismatch".to_string())),
                    };
                    if v >= lo && v <= hi { ip = label as usize; }
                }
                &Instruction::MatchCharRange(reg, lo, hi, label) => {
                    let c = match rreg!(reg) {
                        Value::Char(c) => *c,
                        _ => raise!(VmError::TypeMsg("range pattern type mismatch".to_string())),
                    };
                    if c >= lo && c <= hi { ip = label as usize; }
                }
                &Instruction::MatchStr(reg, idx, label) => {
                    let s = &program.string_pool[idx as usize];
                    if let Value::String(v) = rreg!(reg) {
                        if v.as_ref() == s { ip = label as usize; }
                    }
                }
                &Instruction::MatchBool(reg, val, label) => {
                    if let Value::Bool(b) = rreg!(reg) {
                        if *b == val { ip = label as usize; }
                    }
                }

                // ── Function refs / closures ─────────────────────────────────
                &Instruction::MakeFunc(dst, func_idx) => {
                    let arity = program.functions.get(func_idx as usize)
                        .map(|c| c.num_params as u8).unwrap_or(0);
                    wreg!(dst, Value::Function(func_idx, arity));
                }
                &Instruction::MakeLambda(dst, func_idx) => {
                    let arity = program.functions.get(func_idx as usize)
                        .map(|c| c.num_params as u8).unwrap_or(0);
                    wreg!(dst, Value::Closure(func_idx, arity, Rc::new(Items::from(vec![]))));
                }
                Instruction::MakeClosure(dst, func_idx, captured_regs) => {
                    let (dst, func_idx) = (*dst, *func_idx);
                    let arity = program.functions.get(func_idx as usize)
                        .map(|c| c.num_params as u8).unwrap_or(0);
                    let upvalues: Vec<Value> = captured_regs.iter()
                        .map(|&r| rreg!(r).clone())
                        .collect();
                    wreg!(dst, Value::Closure(func_idx, arity, Rc::new(Items::from(upvalues))));
                }

                // ── String ops ──────────────────────────────────────────────
                &Instruction::StrSplit(dst, str_reg, sep_reg) => {
                    // Borrow both at once — no clone of the full string
                    let parts: Result<Vec<Value>, String> = {
                        let s_val = &self.value_stack[base + str_reg as usize];
                        let sep_val = &self.value_stack[base + sep_reg as usize];
                        match (s_val, sep_val) {
                            // Millions of values from one instruction: it looks for
                            // the pending `##Memory` as it goes and gives up with it
                            // (D-35); the call and the loop turn that raise one come
                            // only after it.
                            (Value::String(s), Value::Char(_)) => split_values(s, sep_val),
                            // An empty delimiter is refused (GLB-079, decided 2026-10-03).
                            (Value::String(_), Value::String(sep)) if sep.is_empty() => raise!(VmError::IndexMsg("$/ delimiter must not be empty".to_string())),
                            (Value::String(s), Value::String(_)) => split_values(s, sep_val),
                            (Value::String(_), other) => raise!(VmError::TypeMsg(format!("$/ delimiter must be a char or string, got {}", other.type_label()))),
                            (other, _) => raise!(VmError::TypeMsg(format!("$/ requires a string on the left, got {}", other.type_label()))),
                        }
                    };
                    let parts = match parts {
                        Ok(parts) => parts,
                        Err(m) => raise!(VmError::Generic(m)),
                    };
                    wreg!(dst, Value::Array(Rc::new(Items::from(parts))));
                }
                // ── Fused split instructions (via zymbol-intrinsics) ────────
                &Instruction::StrSplitCount(dst, str_reg, sep_reg) => {
                    let count = {
                        let s_v   = &self.value_stack[base + str_reg  as usize];
                        let sep_v = &self.value_stack[base + sep_reg as usize];
                        match (s_v, sep_v) {
                            (Value::String(s), Value::Char(c))   => intrinsics::split::count(s.as_str(), *c),
                            // An empty delimiter is refused (GLB-079, decided 2026-10-03).
                            (Value::String(_), Value::String(sep)) if sep.is_empty() => raise!(VmError::IndexMsg("$/ delimiter must not be empty".to_string())),
                            (Value::String(s), Value::String(sep)) => intrinsics::split::count_str(s.as_str(), sep.as_str()),
                            (Value::String(_), o) => raise!(VmError::TypeMsg(format!("$/ delimiter must be a char or string, got {}", o.type_label()))),
                            (o, _) => raise!(VmError::TypeMsg(format!("$/ requires a string on the left, got {}", o.type_label()))),
                        }
                    };
                    wreg!(dst, Value::Int(count));
                }
                &Instruction::StrSplitMap(dst, str_reg, sep_reg, func_reg) => {
                    let callable = rreg!(func_reg).clone();
                    let (s_owned, sep_owned) = {
                        let s_v   = &self.value_stack[base + str_reg as usize];
                        let sep_v = &self.value_stack[base + sep_reg as usize];
                        match (s_v, sep_v) {
                            (Value::String(s), Value::Char(_))   => (s.clone(), sep_v.clone()),
                            // An empty delimiter is refused (GLB-079, decided 2026-10-03).
                            (Value::String(_), Value::String(sep)) if sep.is_empty() => raise!(VmError::IndexMsg("$/ delimiter must not be empty".to_string())),
                            (Value::String(s), Value::String(_)) => (s.clone(), sep_v.clone()),
                            (Value::String(_), o) => raise!(VmError::TypeMsg(format!("$/ delimiter must be a char or string, got {}", o.type_label()))),
                            (o, _) => raise!(VmError::TypeMsg(format!("$/ requires a string on the left, got {}", o.type_label()))),
                        }
                    };
                    let parts = match split_parts(&s_owned, &sep_owned) {
                        Ok(parts) => parts,
                        Err(m) => raise!(VmError::Generic(m)),
                    };
                    // The split first, then the function — the tree-walker's order.
                    if !matches!(callable, Value::Function(..) | Value::Closure(..)) {
                        raise!(VmError::TypeMsg("map requires lambda function".to_string()));
                    }
                    let mut results = Vec::with_capacity(parts.len());
                    let outcome: Result<(), VmError> = 'calls: {
                        for part in parts {
                            let v = Value::String(ZyStr::new(part));
                            match self.call_callable(&callable, [v], program) {
                                Ok(r) => results.push(r),
                                Err(e) => break 'calls Err(e),
                            }
                            if let Err(m) = zymbol_common::memory::within(results.len()) {
                                break 'calls Err(VmError::Generic(m));
                            }
                        }
                        Ok(())
                    };
                    if let Err(e) = outcome { raise!(e); }
                    wreg!(dst, Value::Array(Rc::new(Items::from(results))));
                }
                &Instruction::StrSplitFilter(dst, str_reg, sep_reg, func_reg) => {
                    let callable = rreg!(func_reg).clone();
                    let (s_owned, sep_owned) = {
                        let s_v   = &self.value_stack[base + str_reg as usize];
                        let sep_v = &self.value_stack[base + sep_reg as usize];
                        match (s_v, sep_v) {
                            (Value::String(s), Value::Char(_))   => (s.clone(), sep_v.clone()),
                            // An empty delimiter is refused (GLB-079, decided 2026-10-03).
                            (Value::String(_), Value::String(sep)) if sep.is_empty() => raise!(VmError::IndexMsg("$/ delimiter must not be empty".to_string())),
                            (Value::String(s), Value::String(_)) => (s.clone(), sep_v.clone()),
                            (Value::String(_), o) => raise!(VmError::TypeMsg(format!("$/ delimiter must be a char or string, got {}", o.type_label()))),
                            (o, _) => raise!(VmError::TypeMsg(format!("$/ requires a string on the left, got {}", o.type_label()))),
                        }
                    };
                    let parts = match split_parts(&s_owned, &sep_owned) {
                        Ok(parts) => parts,
                        Err(m) => raise!(VmError::Generic(m)),
                    };
                    // The split first, then the function — the tree-walker's order.
                    if !matches!(callable, Value::Function(..) | Value::Closure(..)) {
                        raise!(VmError::TypeMsg("filter requires lambda function".to_string()));
                    }
                    let mut results = Vec::new();
                    let outcome: Result<(), VmError> = 'calls: {
                        for part in parts {
                            let v = Value::String(ZyStr::new(part));
                            match self.call_callable(&callable, [v.clone()], program) {
                                // A predicate answers a Bool, and no truthiness stands
                                // in for one (GLB-080, as the sort comparator, GLB-024).
                                Ok(Value::Bool(true)) => {
                                    results.push(v);
                                    if let Err(m) = zymbol_common::memory::within(results.len()) {
                                        break 'calls Err(VmError::Generic(m));
                                    }
                                }
                                Ok(Value::Bool(false)) => {}
                                Ok(other) => break 'calls Err(VmError::TypeMsg(format!(
                                    "filter lambda must return boolean, got {}", other.type_label()))),
                                Err(e) => break 'calls Err(e),
                            }
                        }
                        Ok(())
                    };
                    if let Err(e) = outcome { raise!(e); }
                    wreg!(dst, Value::Array(Rc::new(Items::from(results))));
                }
                &Instruction::StrSplitReduce(dst, str_reg, sep_reg, init_reg, func_reg) => {
                    let callable = rreg!(func_reg).clone();
                    let mut acc = rreg!(init_reg).clone();
                    let (s_owned, sep_owned) = {
                        let s_v   = &self.value_stack[base + str_reg as usize];
                        let sep_v = &self.value_stack[base + sep_reg as usize];
                        match (s_v, sep_v) {
                            (Value::String(s), Value::Char(_))   => (s.clone(), sep_v.clone()),
                            // An empty delimiter is refused (GLB-079, decided 2026-10-03).
                            (Value::String(_), Value::String(sep)) if sep.is_empty() => raise!(VmError::IndexMsg("$/ delimiter must not be empty".to_string())),
                            (Value::String(s), Value::String(_)) => (s.clone(), sep_v.clone()),
                            (Value::String(_), o) => raise!(VmError::TypeMsg(format!("$/ delimiter must be a char or string, got {}", o.type_label()))),
                            (o, _) => raise!(VmError::TypeMsg(format!("$/ requires a string on the left, got {}", o.type_label()))),
                        }
                    };
                    let parts = match split_parts(&s_owned, &sep_owned) {
                        Ok(parts) => parts,
                        Err(m) => raise!(VmError::Generic(m)),
                    };
                    // The split first, then the function — the tree-walker's order.
                    if !matches!(callable, Value::Function(..) | Value::Closure(..)) {
                        raise!(VmError::TypeMsg("reduce requires lambda function".to_string()));
                    }
                    let outcome: Result<(), VmError> = 'calls: {
                        for part in parts {
                            let elem = Value::String(ZyStr::new(part));
                            match self.call_callable(&callable, [mem::replace(&mut acc, Value::Unit), elem], program) {
                                Ok(r) => acc = r,
                                Err(e) => break 'calls Err(e),
                            }
                        }
                        Ok(())
                    };
                    if let Err(e) = outcome { raise!(e); }
                    wreg!(dst, acc);
                }
                &Instruction::StrContains(dst, str_reg, elem_reg) => {
                    let result = {
                        let s_val = &self.value_stack[base + str_reg as usize];
                        let e_val = &self.value_stack[base + elem_reg as usize];
                        match (s_val, e_val) {
                            (Value::String(s), Value::Char(c))    => s.contains(*c),
                            (Value::String(s), Value::String(sub)) => s.contains(sub.as_str()),
                            // Strict (D2 revoked, 2026-09-20): answering `false`
                            // to `"ab"$? 5` reads as "the 5 is not there", and
                            // the question was never well written — a string
                            // holds characters. The tree-walker refuses it.
                            (Value::String(_), other) => raise!(VmError::TypeMsg(format!(
                                "string contains only supports char or string search, got {}",
                                other.type_label()
                            ))),
                            (other, _) => raise!(VmError::TypeMsg(format!("cannot search {} - only arrays, tuples, and strings support contains", other.type_label()))),
                        }
                    };
                    wreg!(dst, Value::Bool(result));
                }
                &Instruction::StrSlice(dst, str_reg, lo_reg) => {
                    let lo_val = match self.as_int_for(lo_reg, "slice start") { Ok(v) => v, Err(e) => raise!(e) };
                    let hi_val = match self.as_int_for(lo_reg + 1, "slice end") { Ok(v) => v, Err(e) => raise!(e) };
                    // Strict, and direction-aware (steps 4.3 and 4.4): this used
                    // to clamp with `.max(0).min(len).max(lo)` and had a byte
                    // fast path that could not reverse.
                    let result = match &self.value_stack[base + str_reg as usize] {
                        Value::String(s) => match str_slice(s, lo_val, hi_val) {
                            Ok(r) => r,
                            Err(e) => raise!(e),
                        },
                        other => raise!(VmError::TypeMsg(format!("cannot slice {} - only arrays, tuples, named tuples, and strings support slice", other.type_label()))),
                    };
                    wreg!(dst, Value::String(ZyStr::new(result)));
                }
                &Instruction::ArraySliceCount(dst, arr_reg, lo_reg) => {
                    let lo = match self.as_int_for(lo_reg, "slice start") { Ok(v) => v, Err(e) => raise!(e) };
                    let n  = match self.as_int_for(lo_reg + 1, "slice count") { Ok(v) => v, Err(e) => raise!(e) };
                    let result = match rreg!(arr_reg) {
                        Value::Array(a) => {
                            let a = a.as_ref();
                            match count_span(lo, n, a.len()) { Ok((x, y)) => Value::Array(Rc::new(Items::from(a[x..y].to_vec()))), Err(e) => raise!(e) }
                        }
                        Value::Tuple(t) => {
                            let t = t.as_ref();
                            match count_span(lo, n, t.len()) { Ok((x, y)) => Value::Tuple(Rc::new(Items::from(t[x..y].to_vec()))), Err(e) => raise!(e) }
                        }
                        Value::NamedTuple(f) => {
                            let first = f.first().map(|(k, _)| k.clone());
                            raise!(VmError::TypeMsg(dict_not_positional("d$[a..b]", first.as_deref())));
                        }
                        Value::String(st) => match str_slice_count(st, lo, n) {
                            Ok(r) => Value::String(ZyStr::new(r)),
                            Err(e) => raise!(e),
                        },
                        other => raise!(VmError::TypeMsg(format!("cannot slice {} - only arrays, tuples, named tuples, and strings support slice", other.type_label()))),
                    };
                    wreg!(dst, result);
                }
                &Instruction::StrSliceCount(dst, str_reg, lo_reg) => {
                    let lo = match self.as_int_for(lo_reg, "slice start") { Ok(v) => v, Err(e) => raise!(e) };
                    let n  = match self.as_int_for(lo_reg + 1, "slice count") { Ok(v) => v, Err(e) => raise!(e) };
                    let result = match &self.value_stack[base + str_reg as usize] {
                        Value::String(s) => match str_slice_count(s, lo, n) {
                            Ok(r) => r,
                            Err(e) => raise!(e),
                        },
                        other => raise!(VmError::TypeMsg(format!("cannot slice {} - only arrays, tuples, named tuples, and strings support slice", other.type_label()))),
                    };
                    wreg!(dst, Value::String(ZyStr::new(result)));
                }
                &Instruction::StrChars(dst, src) => {
                    // String → Array<Char> (O(N) once per loop start).
                    // Array/Tuple/NamedTuple → Rc clone, O(1) pass-through.
                    let val = match &self.value_stack[base + src as usize] {
                        Value::String(s) => {
                            let chars: Vec<Value> = s.chars().map(Value::Char).collect();
                            Value::Array(Rc::new(Items::from(chars)))
                        }
                        Value::Array(arr)       => Value::Array(arr.clone()),
                        Value::Tuple(t)         => Value::Tuple(t.clone()),
                        // A dictionary yields its KEYS, in insertion order —
                        // `for k in d` as Python spells it (decision 8). It used
                        // to pass the dictionary through unchanged, so the
                        // indexed read below handed back the VALUES, while the
                        // tree-walker refused to walk one at all: three engines,
                        // two answers, and neither was the decided one.
                        //
                        // With `d[k]` available the key is enough to reach the
                        // value, so no destructuring pattern has to enter `@`.
                        Value::NamedTuple(nt) => Value::Array(Rc::new(
                            Items::from(nt.iter().map(|(k, _)| Value::String(ZyStr::new(k.clone()))).collect::<Vec<_>>()),
                        )),
                        other => raise!(VmError::TypeMsg(format!("can only iterate over ranges, arrays, strings, tuples and dictionaries, got {}", other.type_label()))),
                    };
                    wreg!(dst, val);
                }
                &Instruction::StrCharNext(dst, str_reg, cur_reg) => {
                    let (ch, next) = match (&self.value_stack[base + str_reg as usize],
                                            &self.value_stack[base + cur_reg as usize]) {
                        (Value::String(s), Value::Int(at)) => {
                            let at = *at as usize;
                            // The loop counts characters and stops at the
                            // last, so a cursor past the end or inside a
                            // character is the compiler's bug, not the
                            // program's: refused, never answered with '\0'.
                            match s.as_str().get(at..).and_then(|rest| rest.chars().next()) {
                                Some(c) => (c, at + c.len_utf8()),
                                None => raise!(VmError::PlainMsg(format!(
                                    "internal: string cursor {} outside the text", at))),
                            }
                        }
                        (o, _) => raise!(VmError::TypeError {
                            expected: "String",
                            got: o.type_name().to_string(),
                        }),
                    };
                    wreg!(cur_reg, Value::Int(next as i64));
                    wreg!(dst, Value::Char(ch));
                }
                // ── String modification operators ─────────────────────────────
                &Instruction::StrFindPos(dst, str_reg, pat_reg) => {
                    let positions: Vec<Value> = {
                        let s_val = &self.value_stack[base + str_reg as usize];
                        let p_val = &self.value_stack[base + pat_reg as usize];
                        match (s_val, p_val) {
                            (Value::String(s), Value::Char(c)) => {
                                let c = *c;
                                if s.is_ascii() && c.is_ascii() {
                                    // ASCII fast path: byte_offset == char_offset
                                    s.bytes().enumerate()
                                        .filter(|(_, b)| *b == c as u8)
                                        .map(|(i, _)| Value::Int((i + 1) as i64))
                                        .collect()
                                } else {
                                    // The position of each match, not its ordinal:
                                    // `.filter().enumerate()` numbered the matches,
                                    // and `"ñaña"$?? 'a'` gave [1, 2] (GLB-083).
                                    s.chars().enumerate()
                                        .filter(|(_, ch)| *ch == c)
                                        .map(|(ci, _)| Value::Int((ci + 1) as i64))
                                        .collect()
                                }
                            }
                            // An empty pattern is refused (GLB-078, decided 2026-10-03).
                            (Value::String(_), Value::String(pat)) if pat.is_empty() => {
                                raise!(VmError::IndexMsg("$?? pattern must not be empty".to_string()))
                            }
                            (Value::String(s), Value::String(pat)) => {
                                // Every position the pattern starts at, overlapping —
                                // the tree-walker's answer (GLB-081, decided
                                // 2026-10-03). `match_indices` skipped the overlaps,
                                // so `"aaa"$?? "aa"` gave [1].
                                if s.is_ascii() && pat.is_ascii() {
                                    // ASCII fast path: byte_offset == char_offset
                                    s.as_bytes().windows(pat.len()).enumerate()
                                        .filter(|(_, w)| *w == pat.as_bytes())
                                        .map(|(i, _)| Value::Int((i + 1) as i64))
                                        .collect()
                                } else {
                                    let chars: Vec<char> = s.chars().collect();
                                    let pat: Vec<char> = pat.chars().collect();
                                    chars.windows(pat.len()).enumerate()
                                        .filter(|(_, w)| *w == pat.as_slice())
                                        .map(|(ci, _)| Value::Int((ci + 1) as i64))
                                        .collect()
                                }
                            }
                            (Value::Array(arr), needle) => {
                                let needle = needle.clone();
                                arr.iter().enumerate()
                                    .filter(|(_, v)| v.equals(&needle))
                                    .map(|(i, _)| Value::Int((i + 1) as i64))
                                    .collect()
                            }
                            (Value::Tuple(tup), needle) => {
                                let needle = needle.clone();
                                tup.iter().enumerate()
                                    .filter(|(_, v)| v.equals(&needle))
                                    .map(|(i, _)| Value::Int((i + 1) as i64))
                                    .collect()
                            }
                            (Value::String(_), other) => raise!(VmError::TypeMsg(format!("$?? on string requires char or string value, got {}", other.type_label()))),
                            (other, _) => raise!(VmError::TypeMsg(format!("$?? requires an array, tuple, or string, got {}", other.type_label()))),
                        }
                    };
                    wreg!(dst, Value::Array(Rc::new(Items::from(positions))));
                }
                &Instruction::StrInsert(dst, str_reg, pos_reg, text_reg) => {
                    let result = {
                        let s = match &self.value_stack[base + str_reg as usize] {
                            Value::String(s) => s.clone(),
                            other => raise!(VmError::TypeError { expected: "String", got: other.type_name().to_string() }),
                        };
                        let pos = ri!(pos_reg);
                        let text = match &self.value_stack[base + text_reg as usize] {
                            Value::String(t) => t.clone(),
                            other => raise!(VmError::TypeError { expected: "String", got: other.type_name().to_string() }),
                        };
                        // 1-based: pos=1 inserts at beginning; pos=N+1 appends at end
                        let pos_0based = if pos <= 0 { 0i64 } else { pos - 1 };
                        if s.is_ascii() {
                            let p = (pos_0based.max(0) as usize).min(s.len());
                            let mut r = String::with_capacity(s.len() + text.len());
                            r.push_str(&s[..p]);
                            r.push_str(&text);
                            r.push_str(&s[p..]);
                            r
                        } else {
                            let char_len = s.chars().count() as i64;
                            let p = (pos_0based.max(0).min(char_len)) as usize;
                            let byte_pos = s.char_indices().nth(p).map(|(bi, _)| bi).unwrap_or(s.len());
                            let mut r = String::with_capacity(s.len() + text.len());
                            r.push_str(&s[..byte_pos]);
                            r.push_str(&text);
                            r.push_str(&s[byte_pos..]);
                            r
                        }
                    };
                    wreg!(dst, Value::String(ZyStr::new(result)));
                }
                &Instruction::StrRemove(dst, str_reg, pos_reg, count_reg) => {
                    let result = {
                        let s = match &self.value_stack[base + str_reg as usize] {
                            Value::String(s) => s.clone(),
                            other => raise!(VmError::TypeError { expected: "String", got: other.type_name().to_string() }),
                        };
                        let pos_raw = ri!(pos_reg);
                        let pos = if pos_raw <= 0 { 0usize } else { (pos_raw - 1) as usize };
                        let count = ri!(count_reg).max(0) as usize;
                        if s.is_ascii() {
                            let lo = pos.min(s.len());
                            let hi = (lo + count).min(s.len());
                            let mut r = String::with_capacity(s.len() - (hi - lo));
                            r.push_str(&s[..lo]);
                            r.push_str(&s[hi..]);
                            r
                        } else {
                            let mut indices = s.char_indices();
                            let byte_lo = indices.nth(pos).map(|(bi, _)| bi).unwrap_or(s.len());
                            let byte_hi = if count == 0 {
                                byte_lo
                            } else {
                                // re-scan from byte_lo for `count` more chars
                                let mut h = byte_lo;
                                let mut remaining = count;
                                for (bi, _) in s[byte_lo..].char_indices() {
                                    if remaining == 0 { h = byte_lo + bi; break; }
                                    remaining -= 1;
                                }
                                if remaining > 0 { s.len() } else { h }
                            };
                            let mut r = String::with_capacity(s.len() - (byte_hi - byte_lo));
                            r.push_str(&s[..byte_lo]);
                            r.push_str(&s[byte_hi..]);
                            r
                        }
                    };
                    wreg!(dst, Value::String(ZyStr::new(result)));
                }
                &Instruction::StrReplace(dst, str_reg, pat_reg, rep_reg) => {
                    let result = {
                        let s = match &self.value_stack[base + str_reg as usize] {
                            Value::String(s) => s.clone(),
                            other => raise!(VmError::TypeMsg(format!("$~~ requires a string, got {}", other.type_label()))),
                        };
                        let rep = match &self.value_stack[base + rep_reg as usize] {
                            Value::String(r) => r.clone(),
                            other => raise!(VmError::TypeMsg(format!("$~~ replacement must be a string, got {}", other.type_label()))),
                        };
                        match &self.value_stack[base + pat_reg as usize] {
                            // An empty pattern is refused (GLB-078/079, decided 2026-10-03).
                            Value::String(pat) if pat.is_empty() => raise!(VmError::IndexMsg("$~~ pattern must not be empty".to_string())),
                            Value::String(pat) => s.replace(pat.as_str(), rep.as_str()),
                            Value::Char(c) => s.replace(*c, rep.as_str()),
                            other => raise!(VmError::TypeMsg(format!("$~~ pattern must be a string or char, got {}", other.type_label()))),
                        }
                    };
                    wreg!(dst, Value::String(ZyStr::new(result)));
                }
                &Instruction::StrReplaceN(dst, str_reg, pat_reg, rep_reg, n_reg) => {
                    let result = {
                        let s = match &self.value_stack[base + str_reg as usize] {
                            Value::String(s) => s.clone(),
                            other => raise!(VmError::TypeMsg(format!("$~~ requires a string, got {}", other.type_label()))),
                        };
                        let rep = match &self.value_stack[base + rep_reg as usize] {
                            Value::String(r) => r.clone(),
                            other => raise!(VmError::TypeMsg(format!("$~~ replacement must be a string, got {}", other.type_label()))),
                        };
                        // Strict (D2 revoked, 2026-09-20): a negative count was
                        // clamped to 0, and 0 means "all" in the branch below —
                        // so `"aa"$~~["a":"b":-1]` replaced the WHOLE string.
                        let n_raw = match self.as_int_for(n_reg, "$~~ count") {
                            Ok(v) => v,
                            Err(e) => raise!(e),
                        };
                        if n_raw < 0 {
                            raise!(VmError::IndexMsg(format!(
                                "replacement count must be non-negative, got {}", n_raw)));
                        }
                        let max = n_raw as usize;
                        // Avoid heap-allocating a String for char patterns: use char directly.
                        #[derive(Copy, Clone)]
                        enum Pat<'a> { Ch(char), Str(&'a str) }
                        let pat = match &self.value_stack[base + pat_reg as usize] {
                            Value::String(p) if p.is_empty() => raise!(VmError::IndexMsg("$~~ pattern must not be empty".to_string())),
                            Value::String(p) => Pat::Str(p.as_str()),
                            Value::Char(c) => Pat::Ch(*c),
                            other => raise!(VmError::TypeMsg(format!("$~~ pattern must be a string or char, got {}", other.type_label()))),
                        };
                        if max == 0 {
                            match pat {
                                Pat::Str(p) => s.replace(p, rep.as_str()),
                                Pat::Ch(c)  => s.replace(c, rep.as_str()),
                            }
                        } else {
                            let mut out = String::with_capacity(s.len());
                            let mut remaining = s.as_str();
                            let mut count = 0;
                            while count < max {
                                let found = match pat {
                                    Pat::Str(p) => remaining.find(p).map(|pos| (pos, p.len())),
                                    Pat::Ch(c)  => remaining.find(c).map(|pos| (pos, c.len_utf8())),
                                };
                                if let Some((pos, pat_len)) = found {
                                    out.push_str(&remaining[..pos]);
                                    out.push_str(&rep);
                                    remaining = &remaining[pos + pat_len..];
                                    count += 1;
                                } else {
                                    break;
                                }
                            }
                            out.push_str(remaining);
                            out
                        }
                    };
                    wreg!(dst, Value::String(ZyStr::new(result)));
                }

                Instruction::BuildStr(dst, parts) => {
                    let dst = *dst;
                    let cap: usize = parts.iter().map(|p| match p {
                        BuildPart::Lit(idx) => program.string_pool[*idx as usize].len(),
                        BuildPart::Reg(_) => 4,
                    }).sum();
                    let mut result = String::with_capacity(cap);
                    for part in parts {
                        match part {
                            BuildPart::Lit(idx) => result.push_str(&program.string_pool[*idx as usize]),
                            BuildPart::Reg(r) => {
                                let part = self.numeral_repr(rreg!(*r));
                                result.push_str(&part);
                            }
                        }
                    }
                    wreg!(dst, Value::String(ZyStr::new(result)));
                }

                // ── Dynamic call (lambdas / closures stored in variables) ────
                Instruction::CallDynamic(dst, callee_reg, arg_regs) => {
                    let (dst, callee_reg) = (*dst, *callee_reg);
                    let callable = unsafe { self.value_stack.get_unchecked(base + callee_reg as usize).clone() };

                    // The captures stay behind their `Rc`: cloning the Vec cost
                    // an allocation on every call of a closure (2026-10-17).
                    let (func_idx, upvalues): (FuncIdx, Option<Rc<Items<Value>>>) = match callable {
                        Value::Function(idx, _) => (idx, None),
                        Value::Closure(idx, _, uvs) => (idx, Some(uvs)),
                        other => raise!(VmError::TypeError { expected: "Function", got: other.type_name().to_string() }),
                    };

                    if func_idx as usize >= program.functions.len() {
                        raise!(VmError::UndefinedFunction(func_idx));
                    }
                    let callee_chunk = &program.functions[func_idx as usize];
                    let num_params = callee_chunk.num_params as usize;
                    let num_regs = callee_chunk.num_registers as usize;

                    // A callable value called with the wrong number of
                    // arguments is refused, as the tree-walker refuses it. It
                    // ran: a missing argument arrived as Unit and failed later,
                    // somewhere else, and an extra one was copied over the
                    // callee's captured registers (step P4.6).
                    if arg_regs.len() != num_params {
                        raise!(VmError::Generic(format!(
                            "lambda expects {} arguments, got {}", num_params, arg_regs.len())));
                    }

                    // At most MAX_ACTIVE_CALLS at once, the same number in
                    // the three engines (D7, GLB-133); `frame_stack` holds
                    // `<main>` too. Before anything is touched. No stack check
                    // here: this call pushes a frame on the heap and does not
                    // recurse in Rust — reading the thread's stack on every
                    // call cost ~8 % of a loop of small calls (2026-10-17).
                    if self.frame_stack.len() > zymbol_common::depth::MAX_ACTIVE_CALLS {
                        raise!(VmError::Generic(zymbol_common::depth::exceeded_message()));
                    }
                    memory_check!();

                    // Save caller IP
                    self.frame_stack.last_mut().unwrap().ip = ip as u32;

                    let new_base = self.value_stack.len();
                    grow_regs(&mut self.value_stack, new_base + num_regs);

                    // Copy explicit args into [0..num_args)
                    for (i, &reg) in arg_regs.iter().enumerate() {
                        let val = unsafe { self.value_stack.get_unchecked(base + reg as usize).clone() };
                        // The slot holds the Unit `resize_with` just put there:
                        // written over, not assigned — an assignment dropped the
                        // Unit through an out-of-line `drop_glue` call per
                        // argument (2026-10-17).
                        unsafe { std::ptr::write(self.value_stack.get_unchecked_mut(new_base + i), val); }
                    }

                    // Load upvalues into [num_params..num_params+k)
                    if let Some(uvs) = upvalues {
                        for (i, uv) in uvs.iter().enumerate() {
                            let slot = new_base + num_params + i;
                            if slot < new_base + num_regs {
                                // Over the Unit `resize_with` put there.
                                unsafe { std::ptr::write(self.value_stack.get_unchecked_mut(slot), uv.clone()); }
                            }
                        }
                    }

                    self.forget_destroyed_from(new_base);
                    // Taken only when there is one: `mem::take` built and
                    // dropped an empty `Vec` on every call (2026-10-17).
                    let writeback = if self.pending_output_writeback.is_empty() {
                        None
                    } else {
                        let wb = mem::take(&mut self.pending_output_writeback);
                        // An output argument is LENT to its parameter (GLB-117):
                        // the copy above made two owners of the collection for
                        // as long as the call lasts, and the first edit inside
                        // the function copied all of it. The caller's register
                        // lets go, after every argument has been read —
                        // `g(d<~, d)` still hands the second one what `d` held.
                        // It gets the value back when the frame returns or is
                        // unwound.
                        for &(_, caller_reg) in &wb {
                            put_reg(&mut self.value_stack[base + caller_reg as usize], Value::Unit);
                        }
                        Some(Box::new(wb))
                    };
                    zymbol_common::count::call();
                    push_frame(&mut self.frame_stack, FrameInfo {
                        base: new_base as u32,
                        ip: 0,
                        chunk_idx: func_idx,
                        return_reg: dst,
                        catch_ip: u32::MAX,
                        error: None,
                        writeback,
                    });

                    base = new_base;
                    ip = 0;
                    chunk_idx = func_idx as usize;
                    chunk_ref = get_chunk(program, chunk_idx);
                }

                // ── Stdlib builtin call ───────────────────────────────────────
                Instruction::CallBuiltin(dst, builtin_id, arg_regs) => {
                    let dst = *dst;
                    let builtin_id = *builtin_id;
                    let args: Vec<Value> = arg_regs.iter()
                        .map(|&r| unsafe { self.value_stack.get_unchecked(base + r as usize).clone() })
                        .collect();
                    // `raise!`, not `?`. The `?` propagated straight out of the
                    // interpreter loop without looking for an armed `:!`, so no
                    // hard error from any `std/` function was catchable in this
                    // engine — `!? { m::ln(0.0) } :! ##_ { }` caught it in the
                    // tree-walker and aborted the program here.
                    let result = match crate::stdlib_builtins::call(builtin_id, args, &mut *self.host) {
                        Ok(v) => v,
                        Err(e) => raise!(VmError::Generic(e)),
                    };
                    wreg!(dst, result);
                }

                // ── Array higher-order ops ────────────────────────────────────
                &Instruction::ArrayContains(dst, arr_reg, elem_reg) => {
                    let elem = rreg!(elem_reg).clone();
                    let result = match rreg!(arr_reg) {
                        Value::Array(arr) => arr.as_ref().iter().any(|v| v.equals(&elem)),
                        Value::String(s) => match &elem {
                            Value::Char(c) => s.as_ref().contains(*c),
                            Value::String(sub) => s.as_ref().contains(sub.as_str()),
                            _ => false,
                        },
                        // On a DICTIONARY the question is about the KEY, which
                        // is what `in` asks in Python and in JS. Decision 10
                        // makes reading an absent key an error, so this is what
                        // lets a dictionary built piece by piece be consulted at
                        // all. A POSITIONAL tuple keeps the value question:
                        // there are no keys to ask about.
                        Value::NamedTuple(fields) => match &elem {
                            Value::String(key) => {
                                fields.contains_key(key.as_str())
                            }
                            other => raise!(VmError::TypeMsg(format!("a dictionary is asked about a key, so `$?` needs a String, got {}", other.type_label()))),
                        },
                        Value::Tuple(t) => t.as_ref().iter().any(|v| v.equals(&elem)),
                        other => raise!(VmError::TypeMsg(format!("cannot search {} - only arrays, tuples, and strings support contains", other.type_label()))),
                    };
                    wreg!(dst, Value::Bool(result));
                }
                &Instruction::ArraySlice(dst, arr_reg, lo_reg) => {
                    // hi_reg = lo_reg + 1 by compiler convention
                    let lo = match self.as_int_for(lo_reg, "slice start") { Ok(v) => v, Err(e) => raise!(e) };
                    let hi = match self.as_int_for(lo_reg + 1, "slice end") { Ok(v) => v, Err(e) => raise!(e) };
                    let result = match rreg!(arr_reg) {
                        Value::Array(arr) => {
                            let arr = arr.as_ref();
                            match slice_span(lo, hi, arr.len()) {
                                Ok(SliceSpan::Up(a, b)) => Value::Array(Rc::new(Items::from(arr[a..b].to_vec()))),
                                Ok(SliceSpan::Down(a, b)) => Value::Array(Rc::new(
                                    Items::from((b..=a).rev().map(|p| arr[(p - 1) as usize].clone()).collect::<Vec<_>>()))),
                                Err(e) => raise!(e),
                            }
                        }
                        Value::Tuple(tup) => {
                            let tup = tup.as_ref();
                            match slice_span(lo, hi, tup.len()) {
                                Ok(SliceSpan::Up(a, b)) => Value::Tuple(Rc::new(Items::from(tup[a..b].to_vec()))),
                                Ok(SliceSpan::Down(a, b)) => Value::Tuple(Rc::new(
                                    Items::from((b..=a).rev().map(|p| tup[(p - 1) as usize].clone()).collect::<Vec<_>>()))),
                                Err(e) => raise!(e),
                            }
                        }
                        Value::NamedTuple(fields) => {
                            let fields = fields.as_ref();
                            let len = fields.len() as i64;
                            let lo_norm = (if lo == 0 { 0i64 } else if lo < 0 { len + lo } else { lo - 1 }).max(0).min(len) as usize;
                            let hi_norm = (if hi < 0 { len + hi + 1 } else { hi }).max(0).min(len) as usize;
                            let _ = (lo_norm, hi_norm);
                            // No key-based replacement, and it does not get one:
                            // "the first two keys" is not a question a dictionary
                            // should answer — Python's `dict` has no slicing.
                            let first = fields.first().map(|(k, _)| k.clone());
                            raise!(VmError::TypeMsg(dict_not_positional("d$[a..b]", first.as_deref())));
                        }
                        // Strings slice too. The tree-walker has always allowed
                        // `s$[3..]`; the VM only reached this instruction when
                        // the subject was a runtime value rather than a literal
                        // the compiler could fold, which is why the gap showed
                        // up inside module functions and nowhere else.
                        //
                        // By the same rule as `StrSlice`. This branch kept the
                        // clamp from before D3, so a text whose type was not
                        // known at compile time — a parameter — sliced
                        // backwards to nothing and past its end in silence
                        // (ZYVM-026).
                        Value::String(rc_s) => match str_slice(rc_s, lo, hi) {
                            Ok(r) => Value::String(ZyStr::new(r)),
                            Err(e) => raise!(e),
                        },
                        other => raise!(VmError::TypeMsg(format!("cannot slice {} - only arrays, tuples, named tuples, and strings support slice", other.type_label()))),
                    };
                    wreg!(dst, result);
                }
                // ── `$>`, `$|`, `$<` as a loop (2026-10-17) ────────────────────
                &Instruction::HofItems(dst, coll_reg, func_reg, kind) => {
                    // The callable, the arity of a reduce and then the collection,
                    // as the tree-walker checks them — so an empty collection with
                    // no function is refused too (step 3.5b), and a one-parameter
                    // lambda is a mistake, not a fold (GLB-015 A).
                    let callable = rreg!(func_reg);
                    if !matches!(callable, Value::Function(..) | Value::Closure(..)) {
                        raise!(VmError::TypeMsg(match kind {
                            0 => "map requires lambda function",
                            1 => "filter requires lambda function",
                            _ => "reduce requires lambda function",
                        }.to_string()));
                    }
                    if kind == 2 {
                        if let Value::Function(_, n) | Value::Closure(_, n, _) = callable {
                            let n = *n;
                            if n != 2 {
                                raise!(VmError::Generic(format!(
                                    "reduce lambda requires 2 parameters (accumulator, element), got {n}")));
                            }
                        }
                    }
                    let items = match hof_items(rreg!(coll_reg)) {
                        Some(v) => v,
                        None => {
                            let got = rreg!(coll_reg).type_label();
                            raise!(VmError::TypeMsg(match kind {
                                0 => format!("map requires array, tuple, string or dictionary, got {}", got),
                                1 => format!("filter requires array, tuple, string or dictionary, got {}", got),
                                _ => format!("reduce requires array, tuple, string or dictionary, got {}", got),
                            }))
                        }
                    };
                    wreg!(dst, Value::Array(Rc::new(Items::from(items))));
                }
                &Instruction::HofRebuild(dst, coll_reg, res_reg) => {
                    let results = match mem::replace(
                        unsafe { self.value_stack.get_unchecked_mut(base + res_reg as usize) }, Value::Unit)
                    {
                        Value::Array(rc) => Rc::try_unwrap(rc).unwrap_or_else(|rc| rc.as_ref().clone()).into_vec(),
                        _ => Vec::new(),
                    };
                    let rebuilt = hof_rebuild(rreg!(coll_reg), results);
                    wreg!(dst, rebuilt);
                }
                &Instruction::HofNext(kind, items_reg, idx_reg, acc_reg, out_reg, keep_reg, func_reg) => {
                    let idx = match rreg!(idx_reg) { Value::Int(n) => *n as usize, _ => 0 };
                    // What the previous call answered.
                    if idx > 0 {
                        match kind {
                            0 => {
                                let out = mem::replace(
                                    unsafe { self.value_stack.get_unchecked_mut(base + out_reg as usize) }, Value::Unit);
                                if let Value::Array(rc) = unsafe { self.value_stack.get_unchecked_mut(base + acc_reg as usize) } {
                                    zymbol_common::count::make_mut(rc).push(out);
                                }
                            }
                            1 => {
                                // A predicate answers a Bool, and no truthiness
                                // stands in for one (GLB-080).
                                let keep = match rreg!(out_reg) {
                                    Value::Bool(b) => *b,
                                    other => {
                                        let got = other.type_label();
                                        raise!(VmError::TypeMsg(format!("filter lambda must return boolean, got {}", got)));
                                    }
                                };
                                let elem = mem::replace(
                                    unsafe { self.value_stack.get_unchecked_mut(base + keep_reg as usize) }, Value::Unit);
                                if keep {
                                    if let Value::Array(rc) = unsafe { self.value_stack.get_unchecked_mut(base + acc_reg as usize) } {
                                        zymbol_common::count::make_mut(rc).push(elem);
                                    }
                                }
                            }
                            // The call wrote the new accumulator where it is.
                            _ => {}
                        }
                    }
                    let elem = match unsafe { self.value_stack.get_unchecked_mut(base + items_reg as usize) } {
                        Value::Array(rc) if idx < rc.len() => {
                            mem::replace(&mut zymbol_common::count::make_mut(rc)[idx], Value::Unit)
                        }
                        // Past the last item: on to the next instruction.
                        _ => continue,
                    };
                    wreg!(idx_reg, Value::Int(idx as i64 + 1));
                    // `HofItems` checked it is a function or a closure.
                    let (func_idx, upvalues) = match rreg!(func_reg) {
                        Value::Closure(idx, _, uvs) => (*idx, Some(uvs.clone())),
                        Value::Function(idx, _) => (*idx, None),
                        _ => (FuncIdx::MAX, None),
                    };
                    // The callee returns HERE, to gather and go on.
                    self.frame_stack.last_mut().unwrap().ip = (ip - 1) as u32;
                    let entered = match kind {
                        0 => self.enter_callable(program, func_idx, upvalues, [elem], out_reg),
                        1 => {
                            wreg!(keep_reg, elem.clone());
                            self.enter_callable(program, func_idx, upvalues, [elem], out_reg)
                        }
                        _ => {
                            let acc = mem::replace(
                                unsafe { self.value_stack.get_unchecked_mut(base + acc_reg as usize) }, Value::Unit);
                            self.enter_callable(program, func_idx, upvalues, [acc, elem], acc_reg)
                        }
                    };
                    match entered {
                        Ok((new_base, func_idx)) => {
                            base = new_base;
                            ip = 0;
                            chunk_idx = func_idx as usize;
                            chunk_ref = get_chunk(program, chunk_idx);
                        }
                        Err(e) => raise!(e),
                    }
                }
                &Instruction::ArraySort(dst, arr_reg, ascending, func_reg) => {
                    let arr = match rreg!(arr_reg).clone() {
                        Value::Array(a) => a.as_ref().to_vec(),
                        other => raise!(VmError::TypeMsg(format!("sort requires an array, got {}", other.type_label()))),
                    };
                    let mut items = arr;
                    if func_reg == u16::MAX {
                        // Natural order — refused, before anything moves, when two
                        // elements have none between them (D-08).
                        if let Some((a, b)) = vm_natural_unordered(&items) {
                            raise!(VmError::TypeMsg(format!(
                                "{} cannot order {} and {}\nhelp: give the order with a comparator: $^ (a, b -> …)",
                                if ascending { "$^+" } else { "$^-" },
                                a.type_name(),
                                b.type_name()
                            )));
                        }
                        items.sort_by(vm_natural_cmp);
                        if !ascending {
                            items.reverse();
                        }
                    } else {
                        // Custom comparator: bottom-up merge sort, the tree-walker's
                        // call for call (GLB-108, decided 2026-10-09) — runs of width
                        // 1, 2, 4, …, merged left to right; it was a bubble sort that
                        // visited every pair. Stable by rule B (GLB-073): the left
                        // element is taken unless it does NOT go before the right one
                        // AND the right one goes before it.
                        let callable = rreg!(func_reg).clone();
                        // A comparator that is a comparison of its two
                        // parameters runs without a frame (`call_pure`).
                        let pure = match &callable {
                            Value::Function(idx, _) | Value::Closure(idx, _, _) => program
                                .functions
                                .get(*idx as usize)
                                .filter(|c| c.num_params == 2 && chunk_is_pure(c))
                                .map(|_| *idx),
                            _ => None,
                        };
                        let n = items.len();
                        let outcome: Result<(), VmError> = 'calls: {
                            let mut src = std::mem::take(&mut items);
                            let mut merged: Vec<Value> = Vec::with_capacity(n);
                            let mut width = 1;
                            while width < n {
                                merged.clear();
                                let mut lo = 0;
                                while lo < n {
                                    let mid = (lo + width).min(n);
                                    let hi = (lo + 2 * width).min(n);
                                    let (mut i, mut j) = (lo, mid);
                                    while i < mid && j < hi {
                                        let mut says = [false; 2];
                                        for (k, (x, y)) in [(i, j), (j, i)].into_iter().enumerate() {
                                            let answer = match pure {
                                                // The error stays boxed until it is the
                                                // way out: unboxing it on every answer
                                                // moved a `Result` the size of `VmError`.
                                                Some(f) => self.call_pure(program, f, &callable, &src[x], &src[y]),
                                                None => self.call_callable(
                                                    &callable,
                                                    [src[x].clone(), src[y].clone()],
                                                    program,
                                                ).map_err(Box::new),
                                            };
                                            says[k] = match answer {
                                                // A comparator answers a Bool, and no
                                                // truthiness stands in for one (GLB-024).
                                                Ok(Value::Bool(b)) => b,
                                                Ok(other) => break 'calls Err(VmError::TypeMsg(format!(
                                                    "sort comparator must return a Bool, got {}", other.type_name()))),
                                                Err(e) => break 'calls Err(*e),
                                            };
                                            // The left goes first: no second question.
                                            if k == 0 && says[0] { break; }
                                        }
                                        if says[0] || !says[1] {
                                            push_in_capacity(&mut merged, src[i].clone());
                                            i += 1;
                                        } else {
                                            push_in_capacity(&mut merged, src[j].clone());
                                            j += 1;
                                        }
                                    }
                                    merged.extend_from_slice(&src[i..mid]);
                                    merged.extend_from_slice(&src[j..hi]);
                                    lo = hi;
                                }
                                std::mem::swap(&mut src, &mut merged);
                                width *= 2;
                            }
                            items = src;
                            Ok(())
                        };
                        if let Err(e) = outcome { raise!(e); }
                    }
                    wreg!(dst, Value::Array(Rc::new(Items::from(items))));
                }

                // ── Destructuring ────────────────────────────────────────────
                &Instruction::DestructureCheck(src, wants_tuple) => {
                    let v = rreg!(src);
                    let ok = if wants_tuple {
                        matches!(v, Value::Tuple(_))
                    } else {
                        matches!(v, Value::Array(_))
                    };
                    if !ok {
                        let got = v.type_label();
                        raise!(VmError::Generic(if wants_tuple {
                            format!("tuple pattern '( … )' requires a tuple, got {got}")
                        } else {
                            format!("array pattern '[ … ]' requires an array, got {got}")
                        }));
                    }
                }
                &Instruction::CallableCheck(reg, pipe) => {
                    if !matches!(rreg!(reg), Value::Function(..) | Value::Closure(..)) {
                        raise!(VmError::TypeMsg(if pipe {
                            "pipe operator requires a callable function or lambda"
                        } else {
                            "expression is not callable"
                        }.to_string()));
                    }
                }
                &Instruction::CallableCheckNamed(reg, idx) => {
                    if !matches!(rreg!(reg), Value::Function(..) | Value::Closure(..)) {
                        // The name, not the type it happens to hold: in a line
                        // with several calls the name is what finds the one
                        // that failed (GLB-034).
                        raise!(VmError::TypeMsg(format!(
                            "'{}' is not a function", program.string_pool[idx as usize])));
                    }
                }
                &Instruction::NavStepCheck(coll, idx) => {
                    // A step of a navigation read: its own words, which `ArrayGet`
                    // (the plain index) cannot know it owes (step P4-3).
                    match (rreg!(coll), rreg!(idx)) {
                        (Value::NamedTuple(fields), Value::Int(_)) => {
                            let first = fields.first().map(|(k, _)| k.clone());
                            raise!(VmError::TypeMsg(dict_not_positional("d[n>…]", first.as_deref())));
                        }
                        (_, Value::Int(_)) | (_, Value::String(_)) => {}
                        (_, other) => raise!(VmError::TypeMsg(format!(
                            "a navigation step is a position (Int) or a dictionary key (String), got {}",
                            other.type_label()))),
                    }
                }
                &Instruction::NavRangeCheck(reg) => {
                    // `index`, not `nav range start`: a bound of a navigation
                    // range says what a plain index says, which is what the
                    // other two engines say and what step 3.5b decided. The
                    // label this helper takes IS the message.
                    let a = match self.as_int_for(reg, "index") { Ok(v) => v, Err(e) => raise!(e) };
                    let b = match self.as_int_for(reg + 1, "index") { Ok(v) => v, Err(e) => raise!(e) };
                    // The tree-walker's order: a negative bound is its own
                    // failure, and only then is a zero one. Reversing them made
                    // `v[1>-1..2]` report an index 0 that is not in the program.
                    if a < 0 || b < 0 {
                        raise!(VmError::IndexMsg(
                            "range indices in nav path must be positive integers".to_string()));
                    }
                    if a < 1 || b < 1 {
                        raise!(VmError::IndexMsg(format!(
                            "invalid nav range {}..{} — indices are 1-based", a, b)));
                    }
                }
                &Instruction::LoopStepCheck(step) => {
                    let n = match rreg!(step) {
                        Value::Int(n) => *n,
                        other => raise!(VmError::TypeMsg(format!("step must be an integer, got {}", other.type_label()))),
                    };
                    if n <= 0 {
                        raise!(VmError::Generic(format!("step must be positive, got {n}")));
                    }
                }
                &Instruction::LoopBoundsCheck(start, end) => {
                    // No `for` here: raise! continues the dispatch loop, and
                    // inside an inner loop it would continue that one instead.
                    let bad = match (rreg!(start), rreg!(end)) {
                        (Value::Int(_), Value::Int(_)) => false,
                        _ => true,
                    };
                    if bad {
                        // Both bounds named, as the tree-walker names them.
                        raise!(VmError::TypeMsg(format!(
                            "range bounds must be integers, got {} and {}",
                            rreg!(start).type_label(), rreg!(end).type_label()
                        )));
                    }
                }
                &Instruction::DestroyLocal(reg, name_idx) => {
                    let abs = self.frame_stack.last().unwrap().base as usize + reg as usize;
                    // A second `\` that runs is a use after the first (MEM-8,
                    // GLB-055): the same error a read gives.
                    if !self.destroyed_slots.insert(abs) {
                        let name = program.string_pool[name_idx as usize].clone();
                        raise!(VmError::PlainMsg(format!(
                            "use after destruction: variable '{}' was destroyed after its last use", name)));
                    }
                    wreg!(reg, Value::Unit);
                }
                &Instruction::CheckAlive(reg, name_idx) => {
                    let dead = !self.destroyed_slots.is_empty()
                        && self.destroyed_slots.contains(&(self.frame_stack.last().unwrap().base as usize + reg as usize));
                    if dead {
                        let name = program.string_pool[name_idx as usize].clone();
                        raise!(VmError::PlainMsg(format!(
                            "use after destruction: variable '{}' was destroyed after its last use", name)));
                    }
                }
                &Instruction::Revive(reg) => {
                    if !self.destroyed_slots.is_empty() {
                        let abs = self.frame_stack.last().unwrap().base as usize + reg as usize;
                        self.destroyed_slots.remove(&abs);
                    }
                }
                &Instruction::Pos(dst, src) => {
                    let v = match rreg!(src) {
                        v @ (Value::Int(_) | Value::Float(_)) => v.clone(),
                        other => raise!(VmError::TypeMsg(format!(
                            "unary plus requires numeric operand, got {}", other.type_name()))),
                    };
                    wreg!(dst, v);
                }
                &Instruction::OutputSlotCheck(slot, admits_tuple) => {
                    let bad = match rreg!(slot) {
                        Value::Int(_) => None,
                        Value::Tuple(_) if admits_tuple => None,
                        // Named by its type, and a `##Type` (GLB-033, D1; GLB-042).
                        other => Some(other.type_name()),
                    };
                    if let Some(got) = bad {
                        raise!(VmError::TypeMsg(format!(">>~ slot expects Int, got {got}")));
                    }
                }
                &Instruction::DestructureRest(dst, src, from, trailing) => {
                    let (len, is_tuple) = match rreg!(src) {
                        Value::Array(a) => (a.len(), false),
                        Value::Tuple(t) => (t.len(), true),
                        _ => (0, false),
                    };
                    let lo = (from as usize - 1).min(len);
                    // The trailing names get their share only if the elements
                    // reach that far — the tree-walker's rule, exactly.
                    let end = if trailing > 0 && len > lo + trailing as usize {
                        len - trailing as usize
                    } else {
                        len
                    };
                    let slice: Vec<Value> = match rreg!(src) {
                        Value::Array(a) => a.as_ref().get(lo..end).unwrap_or(&[]).to_vec(),
                        Value::Tuple(t) => t.as_ref().get(lo..end).unwrap_or(&[]).to_vec(),
                        _ => Vec::new(),
                    };
                    let v = if is_tuple { Value::Tuple(Rc::new(Items::from(slice))) } else { Value::Array(Rc::new(Items::from(slice))) };
                    wreg!(dst, v);
                }
                &Instruction::DestructureTail(dst, src, k, from, trailing) => {
                    let len = match rreg!(src) {
                        Value::Array(a) => a.len(),
                        Value::Tuple(t) => t.len(),
                        _ => 0,
                    };
                    let lo = (from as usize - 1).min(len);
                    let v = if trailing > 0 && len > lo + trailing as usize {
                        let i = len - k as usize;
                        match rreg!(src) {
                            Value::Array(a) => a.as_ref().get(i).cloned().unwrap_or(Value::Unit),
                            Value::Tuple(t) => t.as_ref().get(i).cloned().unwrap_or(Value::Unit),
                            _ => Value::Unit,
                        }
                    } else {
                        Value::Unit
                    };
                    wreg!(dst, v);
                }
                &Instruction::DestructureAbsorb(dst, src, from) => {
                    let value = match rreg!(src) {
                        Value::Array(arr) => {
                            let rest = &arr.as_ref()[(from as usize - 1).min(arr.len())..];
                            match rest.len() {
                                0 => Value::Unit,
                                1 => rest[0].clone(),
                                _ => Value::Array(Rc::new(Items::from(rest.to_vec()))),
                            }
                        }
                        Value::Tuple(tup) => {
                            let rest = &tup.as_ref()[(from as usize - 1).min(tup.len())..];
                            match rest.len() {
                                0 => Value::Unit,
                                1 => rest[0].clone(),
                                _ => Value::Tuple(Rc::new(Items::from(rest.to_vec()))),
                            }
                        }
                        _ => Value::Unit,
                    };
                    wreg!(dst, value);
                }

                // ── Tuples ───────────────────────────────────────────────────
                Instruction::MakeTuple(dst, regs) => {
                    let dst = *dst;
                    let items: Vec<Value> = regs.iter().map(|&r| rreg!(r).clone()).collect();
                    wreg!(dst, Value::Tuple(Rc::new(Items::from(items))));
                }

                // ── Named tuples ─────────────────────────────────────────────
                Instruction::MakeNamedTuple(dst, names, regs) => {
                    let dst = *dst;
                    let mut fields = zymbol_common::Dict::with_capacity(names.len());
                    for (name_idx, &reg) in names.iter().zip(regs.iter()) {
                        let name = program.string_pool[*name_idx as usize].clone();
                        let val = rreg!(reg).clone();
                        // The parser refuses a key written twice (GLB-131).
                        fields.insert(name, val);
                    }
                    wreg!(dst, Value::NamedTuple(Rc::new(fields)));
                }
                &Instruction::RequireBool(src, is_and) => {
                    let v = rreg!(src);
                    if !matches!(v, Value::Bool(_)) {
                        let msg = logical_type_error(if is_and { "AND" } else { "OR" }, v);
                        // A wrong TYPE is a `##Type` (D1; GLB-091).
                        raise!(VmError::TypeMsg(msg));
                    }
                }
                &Instruction::RequireDict(src) => {
                    let v = rreg!(src);
                    if !matches!(v, Value::NamedTuple(_)) {
                        let got = v.type_label();
                        raise!(VmError::Generic(format!(
                            "the pattern #(…) requires a dictionary, got {}\nhelp: #(key: name) = d unpacks a dictionary; use (a, b) for a tuple, [a, b] for an array",
                            got
                        )));
                    }
                }
                &Instruction::NamedTupleGet(dst, tuple_reg, field_idx) => {
                    let field_name = &program.string_pool[field_idx as usize];
                    match vm_field_get(rreg!(tuple_reg), field_name) {
                        Ok(v) => wreg!(dst, v),
                        Err(e) => raise!(e),
                    }
                }

                // ── Data ops ─────────────────────────────────────────────────
                &Instruction::NumericEval(dst, src) => {
                    let result = match rreg!(src) {
                        Value::String(s) if num::parse_prefixed(s.as_ref()).is_some() => {
                            // A text that names its base reads in it (D-25).
                            Value::Int(num::parse_prefixed(s.as_ref()).unwrap_or(0))
                        }
                        Value::String(s) => {
                            let s_rc = s.clone();
                            let trimmed = s_rc.as_ref().trim();
                            if let num::Num::Int(i) = num::parse(trimmed) {
                                Value::Int(i)
                            } else if let num::Num::Float(f) = num::parse(trimmed) {
                                Value::Float(f)
                            } else if let Some(normalized) = normalize_unicode_digits(trimmed) {
                                if let num::Num::Int(i) = num::parse(&normalized) {
                                    Value::Int(i)
                                } else if let num::Num::Float(f) = num::parse(&normalized) {
                                    Value::Float(f)
                                } else {
                                    Value::String(s_rc)
                                }
                            } else {
                                Value::String(s_rc)
                            }
                        }
                        Value::Int(n) => Value::Int(*n),
                        Value::Float(f) => Value::Float(*f),
                        // A character is a number: its code (D-25). The
                        // digit's value is the text's reading, `#|"{c}"|`.
                        Value::Char(c) => Value::Int(*c as i64),
                        other => other.clone(),
                    };
                    wreg!(dst, result);
                }
                &Instruction::IsArray(dst, src) => {
                    let is_arr = matches!(rreg!(src), Value::Array(_));
                    wreg!(dst, Value::Bool(is_arr));
                }
                &Instruction::TypeOf(dst, src) => {
                    let val = rreg!(src).clone();
                    let tuple_val = if matches!(&val, Value::Error(_)) {
                        Value::Tuple(Rc::new(Items::from(vec![
                            Value::String(ZyStr::new(val.tw_type_name_owned())),
                            Value::Int(val.error_message_len()),
                            val.clone(),
                        ])))
                    } else {
                        let (type_sym, len) = val.type_metadata();
                        Value::Tuple(Rc::new(Items::from(vec![
                            Value::String(ZyStr::new(type_sym.to_string())),
                            Value::Int(len),
                            val,
                        ])))
                    };
                    wreg!(dst, tuple_val);
                }

                &Instruction::BaseConvert(dst, src, radix) => {
                    // Three doors (D-25): a base gives the text in that base,
                    // radix 0 — the bare bars `|…|` — gives the character.
                    // Each takes a Char, an Int, or a text in any base.
                    let n = match rreg!(src) {
                        Value::Char(ch) => *ch as i64,
                        Value::Int(n) => *n,
                        Value::String(s) => {
                            let default = if radix == 0 { 10 } else { radix as u32 };
                            match num::parse_base_text(s.as_ref(), default) {
                                Ok(n) => n,
                                Err(e) => match e.family_and_message() {
                                    ("Range", m) => raise!(VmError::RangeMsg(m)),
                                    (_, m) => raise!(VmError::ParseMsg(m)),
                                },
                            }
                        }
                        other if radix == 0 => raise!(VmError::TypeMsg(format!(
                            "|…| works with char, int, or string, got {}", other.type_label()))),
                        other => raise!(VmError::TypeMsg(format!(
                            "base conversion expressions work with char, int, or string, got {}",
                            other.type_label()))),
                    };
                    let result = if radix == 0 {
                        // A code with no character is `##Range` (GLB-113).
                        match u32::try_from(n).ok().and_then(char::from_u32) {
                            Some(c) => Value::Char(c),
                            None => raise!(VmError::CodeOutOfRange { prefix: "" }),
                        }
                    } else {
                        Value::String(ZyStr::new(num::base_string(n, radix as u32)))
                    };
                    wreg!(dst, result);
                }

                // ── Try/catch (GLB-010) ───────────────────────────────────────
                // The handler this `!?` replaces is saved in its own register,
                // packed as `pending_len << 32 | catch_ip`: re-armed on the way
                // out, and the pending errors truncated back to what they were,
                // which discards any that belonged to a `!?` inside this one.
                &Instruction::TryBegin(catch_label, save) => {
                    let packed = {
                        let frame = self.frame_stack.last_mut().unwrap();
                        let pending = frame.error.as_ref().map_or(0, |e| e.pending.len());
                        let outer = std::mem::replace(&mut frame.catch_ip, catch_label);
                        ((pending as i64) << 32) | outer as i64
                    };
                    wreg!(save, Value::Int(packed));
                }
                &Instruction::TryEnd(save) => {
                    let outer = match rreg!(save) { Value::Int(n) => (*n & 0xFFFF_FFFF) as u32, _ => u32::MAX };
                    self.frame_stack.last_mut().unwrap().catch_ip = outer;
                }
                &Instruction::TryLand(save, err_reg) => {
                    let (outer, keep) = match rreg!(save) {
                        Value::Int(n) => ((*n & 0xFFFF_FFFF) as u32, (*n >> 32) as usize),
                        _ => (u32::MAX, 0),
                    };
                    let mut pending = self.in_flight.take().unwrap_or_else(|| Pending {
                        tag: 0,
                        err: VmError::Generic("unknown error".to_string()),
                        kind: "_",
                        origin_ip: self.cur_ip,
                        origin_chunk: self.cur_chunk,
                    });
                    pending.tag = save;
                    let value = Value::Error(ZyStr::new(format!("##{}({})", pending.kind, pending.err)));
                    {
                        let frame = self.frame_stack.last_mut().unwrap();
                        frame.catch_ip = outer;
                        let errors = frame.error.get_or_insert_with(Default::default);
                        errors.pending.truncate(keep);
                        errors.pending.push(pending);
                    }
                    wreg!(err_reg, value);
                }
                &Instruction::TryHandled(tag) => {
                    if let Some(errors) = self.frame_stack.last_mut().unwrap().error.as_mut() {
                        if errors.pending.last().is_some_and(|p| p.tag == tag) {
                            errors.pending.pop();
                        }
                    }
                }
                &Instruction::TryCause(cleanup, save, guard) => {
                    if let Some(errors) = self.frame_stack.last_mut().unwrap().error.as_mut() {
                        if let [.., first, last] = errors.pending.as_slice() {
                            if last.tag == cleanup && (first.tag == save || first.tag == guard) {
                                errors.pending.pop();
                            }
                        }
                    }
                }
                &Instruction::TryRethrow(tag) => {
                    let pending = match self.frame_stack.last_mut().unwrap().error.as_mut() {
                        Some(errors) if errors.pending.last().is_some_and(|p| p.tag == tag) => errors.pending.pop(),
                        _ => None,
                    };
                    if let Some(p) = pending {
                        // From where it was first raised: an uncaught rethrow is
                        // located at that instruction, not at the end of the `!?`.
                        self.cur_ip = p.origin_ip;
                        self.cur_chunk = p.origin_chunk;
                        raise_kind!(p.err, p.kind);
                    }
                }

                // ── Shell execution ───────────────────────────────────────────
                Instruction::BashExec(dst, parts) => {
                    let dst = *dst;
                    let passes_function = parts.iter().any(|part| {
                        matches!(part, BuildPart::Reg(r) if holds_function(rreg!(*r)))
                    });
                    if passes_function {
                        raise!(VmError::Generic(
                            "cannot use function in bash command interpolation".to_string()
                        ));
                    }
                    // The text as written is the command; each value, its quoted
                    // words (G2). One the shell cannot take as a word (`cmd.exe`
                    // and a `%`) is a soft ##IO, and nothing runs.
                    let mut cmd = String::new();
                    let mut refused = None;
                    for part in parts {
                        match part {
                            BuildPart::Lit(idx) => cmd.push_str(&program.string_pool[*idx as usize]),
                            BuildPart::Reg(r) => {
                                let mut words = Vec::new();
                                shell_words(rreg!(*r), &mut words);
                                let mut quoted = Vec::with_capacity(words.len());
                                for w in &words {
                                    match zymbol_common::shell::quote_word(w) {
                                        Ok(q) => quoted.push(q),
                                        Err(msg) => { refused = Some(msg); break; }
                                    }
                                }
                                cmd.push_str(&quoted.join(" "));
                            }
                        }
                        if refused.is_some() { break; }
                    }
                    if let Some(msg) = refused {
                        wreg!(dst, Value::Error(ZyStr::new(format!("##IO({})", msg))));
                        continue;
                    }
                    let out = match run_in_shell(&cmd) { Ok(o) => o, Err(e) => raise!(e.into()) };
                    // A status other than 0 is a soft ##IO error (GAP-GOL-011, D2).
                    if !out.status.success() {
                        let said = zymbol_common::shell::failure_text(&out);
                        wreg!(dst, Value::Error(ZyStr::new(format!(
                            "##IO({})",
                            zymbol_common::shell::exit_failure_message(out.status.code(), &said)))));
                        continue;
                    }
                    // Capture both stdout and stderr (mirrors tree-walker behavior)
                    let mut result = String::from_utf8_lossy(&out.stdout).into_owned();
                    if !out.stderr.is_empty() {
                        let stderr_str = String::from_utf8_lossy(&out.stderr);
                        if result.is_empty() {
                            result = stderr_str.into_owned();
                        } else {
                            result.push_str(&stderr_str);
                        }
                    }
                    // Strip trailing newline (consistent with shell $(...) behavior)
                    let result = result.trim_end_matches('\n').to_string();
                    wreg!(dst, Value::String(ZyStr::new(result)));
                }

                // ── Execute expression </ path /> ─────────────────────────────
                Instruction::Execute(dst, parts) => {
                    let dst = *dst;
                    // The first part is the path, each one after it an argument
                    // (D10); without any the subscript inherits the caller's.
                    let text = |part: &BuildPart| match part {
                        BuildPart::Lit(idx) => program.string_pool[*idx as usize].to_string(),
                        BuildPart::Reg(r) => rreg!(*r).to_string_repr(),
                    };
                    let cmd = parts.first().map(&text).unwrap_or_default();
                    let sub_args: Vec<String> = parts.iter().skip(1).map(&text).collect();
                    // GLB-017 I, decided 2026-09-26: in this process, down
                    // the road `zymbol run --vm` takes, through the runner the
                    // CLI installs. The same refusal as the tree-walker when
                    // there is no such file.
                    let path = std::path::PathBuf::from(&cmd);
                    if !path.exists() {
                        raise!(VmError::IoMsg(format!("file not found: {}", path.display())));
                    }
                    let Some(runner) = self.subscript_runner.clone() else {
                        raise!(VmError::IoMsg(format!(
                            "cannot run '{}': a subscript needs the zymbol command, and this program runs without it",
                            path.display()
                        )));
                    };
                    // D2 and D8: a status the subscript GIVES is a soft ##IO
                    // error; a failure is still raised (GLB-017 I).
                    match runner(&path, &sub_args) {
                        Ok((printed, 0)) => wreg!(dst, Value::String(ZyStr::new(printed))),
                        Ok((printed, code)) => wreg!(dst, Value::Error(ZyStr::new(format!(
                            "##IO({})",
                            zymbol_common::shell::exit_failure_message(Some(code), &printed))))),
                        Err(failure) => raise!(VmError::Generic(failure)),
                    }
                }

                // ── Format ops ────────────────────────────────────────────────
                // GAP-ZYB-001: the same four operations with the decimal count
                // in a register. The count is read, checked, and the immediate
                // path below does the rest.
                &Instruction::FmtThousandsDyn(dst, src, prec_kind, prec_reg) => {
                    let n = match vm_precision_from(rreg!(prec_reg)) {
                        Ok(n) => n,
                        Err(e) => raise!(e),
                    };
                    let v = match vm_written_from(rreg!(src)) {
                        Some(v) => v,
                        // The tree-walker rejects a non-number here; returning
                        // 0.0 silently made the two engines disagree.
                        None => raise!(VmError::TypeMsg(format!("format expressions only work with numbers, got {}", rreg!(src).type_label()))),
                    };
                    let s = map_numeral_number(vm_fmt_thousands(v, prec_kind, n), self.numeral_mode);
                    wreg!(dst, Value::String(ZyStr::new(s)));
                }
                &Instruction::FmtScientificDyn(dst, src, prec_kind, prec_reg) => {
                    let n = match vm_precision_from(rreg!(prec_reg)) {
                        Ok(n) => n,
                        Err(e) => raise!(e),
                    };
                    let v = match vm_written_from(rreg!(src)) {
                        Some(v) => v,
                        // The tree-walker rejects a non-number here; returning
                        // 0.0 silently made the two engines disagree.
                        None => raise!(VmError::TypeMsg(format!("format expressions only work with numbers, got {}", rreg!(src).type_label()))),
                    };
                    let s = map_numeral_number(vm_fmt_scientific(v, prec_kind, n), self.numeral_mode);
                    wreg!(dst, Value::String(ZyStr::new(s)));
                }
                &Instruction::RoundFloatDyn(dst, src, prec_reg) => {
                    let n = match vm_precision_from(rreg!(prec_reg)) {
                        Ok(n) => n,
                        Err(e) => raise!(e),
                    };
                    let f = match vm_number_from(rreg!(src)) {
                        Ok(f) => f,
                        Err(e) => raise!(e),
                    };
                    wreg!(dst, Value::Float(num::round_written(f, n)));
                }
                &Instruction::TruncFloatDyn(dst, src, prec_reg) => {
                    let n = match vm_precision_from(rreg!(prec_reg)) {
                        Ok(n) => n,
                        Err(e) => raise!(e),
                    };
                    let f = match vm_number_from(rreg!(src)) {
                        Ok(f) => f,
                        Err(e) => raise!(e),
                    };
                    wreg!(dst, Value::Float(num::trunc_written(f, n)));
                }
                &Instruction::FmtThousands(dst, src, prec_kind, prec_n) => {
                    let v = match vm_written_from(rreg!(src)) {
                        Some(v) => v,
                        // The tree-walker rejects a non-number here; returning
                        // 0.0 silently made the two engines disagree.
                        None => raise!(VmError::TypeMsg(format!("format expressions only work with numbers, got {}", rreg!(src).type_label()))),
                    };
                    let s = map_numeral_number(vm_fmt_thousands(v, prec_kind, prec_n), self.numeral_mode);
                    wreg!(dst, Value::String(ZyStr::new(s)));
                }
                &Instruction::FmtScientific(dst, src, prec_kind, prec_n) => {
                    let v = match vm_written_from(rreg!(src)) {
                        Some(v) => v,
                        // The tree-walker rejects a non-number here; returning
                        // 0.0 silently made the two engines disagree.
                        None => raise!(VmError::TypeMsg(format!("format expressions only work with numbers, got {}", rreg!(src).type_label()))),
                    };
                    let s = map_numeral_number(vm_fmt_scientific(v, prec_kind, prec_n), self.numeral_mode);
                    wreg!(dst, Value::String(ZyStr::new(s)));
                }

                // ── Precision ops ─────────────────────────────────────────────
                &Instruction::RoundFloat(dst, src, precision) => {
                    let f = match rreg!(src) {
                        Value::Int(n) => *n as f64,
                        Value::Float(f) => *f,
                        // Digits in any script (a number rendered under a numeral
                        // mode rounds like its ASCII twin); a string that is not a
                        // number at all is an error, as it is in the tree-walker —
                        // it used to become 0.0 without a word.
                        Value::String(s) => match ascii_digits(s.as_ref().trim()).parse::<f64>() {
                            Ok(f) => f,
                            Err(_) => raise!(VmError::ParseMsg(format!(
                                "cannot convert string '{}' to number for rounding", s.as_ref()
                            ))),
                        },
                        other => raise!(VmError::TypeMsg(format!("round expressions only work with numbers or numeric strings, got {}", other.type_label()))),
                    };
                    wreg!(dst, Value::Float(num::round_written(f, precision as u32)));
                }
                &Instruction::TruncFloat(dst, src, precision) => {
                    let f = match rreg!(src) {
                        Value::Int(n) => *n as f64,
                        Value::Float(f) => *f,
                        Value::String(s) => match ascii_digits(s.as_ref().trim()).parse::<f64>() {
                            Ok(f) => f,
                            Err(_) => raise!(VmError::ParseMsg(format!(
                                "cannot convert string '{}' to number for truncation", s.as_ref()
                            ))),
                        },
                        other => raise!(VmError::TypeMsg(format!("truncate expressions only work with numbers or numeric strings, got {}", other.type_label()))),
                    };
                    wreg!(dst, Value::Float(num::trunc_written(f, precision as u32)));
                }

                // ── Error check ───────────────────────────────────────────────
                &Instruction::IsError(dst, src) => {
                    let is_err = matches!(rreg!(src), Value::Error(_));
                    wreg!(dst, Value::Bool(is_err));
                }
                // ##Kind("message") — the same form a soft error from std/*
                // prints as, and the one `#?` and `:!` read the kind back from.
                // `##Kind` as a pattern: the value is an error, and of that kind.
                // An error is held as its display, "##Kind(message)".
                &Instruction::ErrorKindIs(dst, src, kind_idx) => {
                    let is = match rreg!(src) {
                        Value::Error(s) => s.as_ref()
                            .strip_prefix("##")
                            .and_then(|t| t.strip_prefix(program.string_pool[kind_idx as usize].as_str()))
                            .is_some_and(|t| t.starts_with('(')),
                        _ => false,
                    };
                    wreg!(dst, Value::Bool(is));
                }
                &Instruction::ErrorMessage(dst, src) => {
                    let msg = match rreg!(src) {
                        Value::Error(s) => {
                            let t = s.as_ref();
                            match (t.find('('), t.strip_suffix(')')) {
                                (Some(i), Some(body)) => body[i + 1..].to_string(),
                                _ => String::new(),
                            }
                        }
                        _ => String::new(),
                    };
                    wreg!(dst, Value::String(ZyStr::new(msg)));
                }
                &Instruction::MakeError(dst, kind_idx, msg) => {
                    let v = match rreg!(msg) {
                        Value::String(m) => Value::Error(ZyStr::new(format!(
                            "##{}({})", program.string_pool[kind_idx as usize], m.as_ref()))),
                        other => raise!(VmError::TypeMsg(format!(
                            "an error's message is a String, got {}", other.type_label()))),
                    };
                    wreg!(dst, v);
                }
                &Instruction::LoadErrorKind(dst) => {
                    let kind = self.frame_stack.last()
                        .and_then(|f| f.error.as_ref())
                        .and_then(|e| e.pending.last())
                        .map(|p| p.kind.to_string())
                        .unwrap_or_default();
                    unsafe { *self.value_stack.get_unchecked_mut(base + dst as usize) = Value::String(ZyStr::new(kind)); }
                }

                // ── Output param writeback setup ──────────────────────────────
                Instruction::SetupOutputWriteback(pairs) => {
                    self.pending_output_writeback = pairs.iter()
                        .map(|&(param_idx, caller_reg)| (param_idx as usize, caller_reg))
                        .collect();
                }

                &Instruction::RaiseError(msg_idx) => {
                    let msg = program.string_pool[msg_idx as usize].clone();
                    raise!(VmError::Generic(msg));
                }

                &Instruction::LoadGlobal(dst, gvar_idx) => {
                    if let Some(name) = self.destroyed_globals.get(&gvar_idx) {
                        raise!(VmError::PlainMsg(format!(
                            "use after destruction: variable '{}' was destroyed \
                             after its last use", name)));
                    }
                    let val = self.global_vars
                        .get(gvar_idx as usize)
                        .cloned()
                        .unwrap_or(Value::Unit);
                    wreg!(dst, val);
                }

                &Instruction::StoreGlobal(gvar_idx, src) => {
                    // Assigning revives a destroyed name: `\` ends a life, it
                    // does not burn the name. Almost no program destroys a
                    // global, so the map is nearly always empty: skip the hash.
                    if !self.destroyed_globals.is_empty() {
                        self.destroyed_globals.remove(&gvar_idx);
                    }
                    // The edit that detached this slot is done: what it wrote
                    // is stored below, and there is nothing left to put back.
                    self.detached_global = None;
                    let val = rreg!(src).clone();
                    if let Some(slot) = self.global_vars.get_mut(gvar_idx as usize) {
                        *slot = val;
                    }
                }

                // The receiver of an edit of module state was loaded into `reg`
                // (left to right: before its operands). If the slot still holds
                // that same value, nothing wrote the state meanwhile: the slot
                // lets go of it, the register is its only owner, and the edit
                // that follows writes in place instead of copying the
                // collection. If an operand did write the state, the slot holds
                // something else: it is left alone, the edit runs on what was
                // loaded, and `StoreGlobal` puts that over it.
                &Instruction::DetachGlobal(gvar_idx, reg) => {
                    let abs = base + reg as usize;
                    let same = match (self.global_vars.get(gvar_idx as usize), &self.value_stack[abs]) {
                        (Some(Value::Array(a)), Value::Array(b)) => Rc::ptr_eq(a, b),
                        (Some(Value::Tuple(a)), Value::Tuple(b)) => Rc::ptr_eq(a, b),
                        (Some(Value::NamedTuple(a)), Value::NamedTuple(b)) => Rc::ptr_eq(a, b),
                        // `s = s "x"`: `ConcatStr` grows the text in its own
                        // buffer only when nothing else holds it (ZYVM-023).
                        (Some(Value::String(a)), Value::String(b)) => a.shares_buffer(b),
                        _ => false,
                    };
                    if same {
                        self.global_vars[gvar_idx as usize] = Value::Unit;
                        self.detached_global = Some((gvar_idx, abs));
                    }
                }

                // `d.a$+ v` is `d = d.a$~ (d.a$+ v)`: the element was read into
                // `elem` and is about to be edited there. If its place still
                // holds that same value and nothing else shares the way to it,
                // the place lets go of it, as `DetachGlobal` does with a slot:
                // `elem` is its only owner and the edit writes in place. If not,
                // nothing happens here and the edit works on a copy.
                &Instruction::DetachAt(root, step, elem, deep) => {
                    let path = match (deep, rreg!(step)) {
                        (true, Value::Array(p)) => p.clone(),
                        (_, one) => Rc::new(Items::from(vec![one.clone()])),
                    };
                    let (root, elem) = (base + root as usize, base + elem as usize);
                    // The two are different registers: `elem` is a temporary.
                    let edited = self.value_stack[elem].clone();
                    if let Some(place) = place_in(&mut self.value_stack[root], &path) {
                        let same = match (&*place, &edited) {
                            (Value::Array(a), Value::Array(b)) => Rc::ptr_eq(a, b),
                            (Value::Tuple(a), Value::Tuple(b)) => Rc::ptr_eq(a, b),
                            (Value::NamedTuple(a), Value::NamedTuple(b)) => Rc::ptr_eq(a, b),
                            (Value::String(a), Value::String(b)) => a.shares_buffer(b),
                            _ => false,
                        };
                        if same {
                            *place = Value::Unit;
                            self.detached_at = Some((root, path, elem));
                        }
                    }
                }

                &Instruction::AssertAppend(reg, element) => {
                    if let Some(e) = append_refusal(rreg!(reg), rreg!(element)) {
                        raise!(e);
                    }
                }

                &Instruction::DestroyGlobal(gvar_idx, name_idx) => {
                    let name = self.string_rcs[name_idx as usize].to_string();
                    if self.destroyed_globals.contains_key(&gvar_idx) {
                        raise!(VmError::PlainMsg(format!(
                            "use after destruction: variable '{}' was destroyed \
                             after its last use", name)));
                    }
                    self.destroyed_globals.insert(gvar_idx, name);
                    if let Some(slot) = self.global_vars.get_mut(gvar_idx as usize) {
                        *slot = Value::Unit;
                    }
                }

                // ── TUI primitives ──────────────────────────────────────────────
                &Instruction::Sleep(reg) => {
                    let ms = match rreg!(reg) {
                        Value::Int(n) if *n >= 0 => *n as u64,
                        Value::Int(n) => raise!(VmError::Generic(format!(
                            "@~ requires non-negative duration, got {}", n))),
                        other => raise!(VmError::TypeMsg(format!("@~ requires integer milliseconds, got {}", other.type_label()))),
                    };
                    // Under --keys the script's WAIT counts polls, not time (D11):
                    // that terminal's sleep does nothing.
                    self.terminal.sleep(ms);
                }

                Instruction::ClearScreen => {
                    self.terminal.clear();
                }

                &Instruction::QueryTerminalSize(dst) => {
                    let (cols, rows) = self.terminal.size();
                    wreg!(dst, Value::Tuple(std::rc::Rc::new(Items::from(vec![Value::Int(rows as i64), Value::Int(cols as i64)]))));
                }

                &Instruction::ReadKey(dst, blocking) => {
                    let (ch, _) = match self.terminal.read_key(blocking, &mut self.output) {
                        Ok(k) => k,
                        Err(host::TerminalError::Raise(e)) => raise!(VmError::Generic(e)),
                        Err(host::TerminalError::Abort(e)) => return Err(VmError::Generic(e)),
                    };
                    wreg!(dst, Value::Char(ch));
                }

                &Instruction::ReadKeyMods(dst, mods_dst, blocking) => {
                    let (ch, mods) = match self.terminal.read_key(blocking, &mut self.output) {
                        Ok(k) => k,
                        Err(host::TerminalError::Raise(e)) => raise!(VmError::Generic(e)),
                        Err(host::TerminalError::Abort(e)) => return Err(VmError::Generic(e)),
                    };
                    wreg!(dst, Value::Char(ch));
                    wreg!(mods_dst, Value::Int(mods));
                }

                Instruction::ReadLine(dst, prompt_reg, kind) => {
                    // Read / validate / re-prompt loop (mirrors the tree-walker). An empty
                    // raw line means EOF (a typed blank line is "\n"); EOF aborts so a failed
                    // constraint cannot spin forever on a closed pipe.
                    // The loop breaks with a Result and the error is raised after
                        // it: a `raise!` in here would `continue` THIS loop, which
                        // read end-of-input again with the handler already spent,
                        // so `!? { << n } :! { }` never caught it.
                    let value: Result<Value, VmError> = loop {
                        let prompt = prompt_reg.map(|pr| self.numeral_repr(rreg!(pr)));
                        let line = match self.terminal.read_line(prompt.as_deref()) {
                            Ok(l) => l,
                            Err(e) => break Err(VmError::Generic(e)),
                        };
                        if line.is_empty() {
                            break Err(VmError::Generic(format!(
                                "end of input while waiting for {}", vm_describe_input_kind(kind)
                            )));
                        }
                        match vm_validate_input(line.trim(), kind) {
                            Ok(v) => break Ok(v),
                            Err(hint) => self.terminal.input_hint(&hint),
                        }
                    };
                    let value = match value { Ok(v) => v, Err(e) => raise!(e) };
                    wreg!(*dst, value);
                }

                &Instruction::ShowCursor(r_pos) => {
                    // `>>~ (row, col)` with nothing to print (D-16): in the
                    // tree-walker's order and words — the place's shape, its
                    // range, then whether a `>>|` is open.
                    let place: Result<[i64; 2], String> = match rreg!(r_pos) {
                        Value::Tuple(t) if t.len() == 2 => match (&t[0], &t[1]) {
                            (Value::Int(r), Value::Int(c)) => Ok([*r, *c]),
                            (Value::Int(_), other) | (other, _) => Err(format!(
                                ">>~ slot expects Int, got {}", other.type_name())),
                        },
                        other => Err(format!(
                            "{}, got {}", zymbol_common::screen::CARET_SHAPE, other.type_name())),
                    };
                    let place = match place {
                        Ok(p) => p,
                        Err(m) => raise!(VmError::TypeMsg(m)),
                    };
                    let caret = match zymbol_common::screen::caret(place[0], place[1]) {
                        Ok(c) => c,
                        Err(m) => raise!(VmError::Generic(m.to_string())),
                    };
                    if self.tui_open == 0 {
                        raise!(VmError::Generic(zymbol_common::screen::CARET_OUTSIDE.to_string()));
                    }
                    self.terminal.set_caret(caret);
                }

                Instruction::PrintAt(r_pos, item_regs) => {
                    let pos_val = rreg!(*r_pos).clone();
                    let (fila, col, bks, fg, bg) = vm_extract_pos(pos_val);
                    let at = match (fila, col) {
                        (Some(r), Some(c)) => Some((r, c)),
                        _ => None,
                    };
                    let style = host::Style {
                        bold: bks & 1 != 0,
                        italic: bks & 2 != 0,
                        underline: bks & 4 != 0,
                        fg: fg.map(|n| n as u8),
                        bg: bg.map(|n| n as u8),
                    };
                    let text: String = item_regs.iter()
                        .map(|&r| self.numeral_repr(rreg!(r)))
                        .collect();
                    self.terminal.print_at(at, style, &text);
                }

                Instruction::EnterTui => {
                    match self.terminal.enter_tui() {
                        Ok(captures) => {
                            self.tui_open += 1;
                            if captures {
                                self.tui_captured += 1;
                            }
                        }
                        Err(e) => raise!(VmError::Generic(e)),
                    }
                }

                Instruction::ExitTui => {
                    // If ExitTui is skipped (@:label! / error), `run` gives the
                    // terminal back on its way out.
                    if self.tui_open > 0 {
                        self.tui_open -= 1;
                        if self.tui_captured > 0 {
                            self.tui_captured -= 1;
                        }
                        self.terminal.exit_tui(&mut self.output)?;
                    }
                }

                &Instruction::HotInit(dst, neutral) => {
                    if matches!(rreg!(dst), Value::Unit) {
                        let val = match neutral {
                            zymbol_bytecode::HotNeutral::Int => Value::Int(0),
                            zymbol_bytecode::HotNeutral::IntOne => Value::Int(1),
                            zymbol_bytecode::HotNeutral::Array => Value::Array(Rc::new(Items::new())),
                            zymbol_bytecode::HotNeutral::String => Value::String(ZyStr::from_str_ref("")),
                        };
                        wreg!(dst, val);
                    }
                }

                &Instruction::LoadCliArgs(dst) => {
                    let arr: Vec<Value> = self.cli_args.iter()
                        .map(|s| Value::String(ZyStr::from_str_ref(s)))
                        .collect();
                    wreg!(dst, Value::Array(Rc::new(Items::from(arr))));
                }

                Instruction::Halt => return Ok(Value::Unit),
            }
        }
    }

    // ── Helpers ──────────────────────────────────────────────────────────────

    #[inline(always)]
    fn reg_get(&self, reg: Reg) -> &Value {
        let base = self.frame_stack.last().unwrap().base as usize;
        &self.value_stack[base + reg as usize]
    }

    #[inline(always)]
    /// The same read, but naming the operation that asked — which is how the
    /// tree-walker words it: `slice start must be an integer, got String`
    /// rather than a bare `this needs Int and got String` (step 4.3).
    fn as_int_for(&self, reg: Reg, what: &str) -> Result<i64, VmError> {
        match self.reg_get(reg) {
            Value::Int(n) => Ok(*n),
            other => Err(VmError::TypeMsg(format!(
                "{} must be an integer, got {}", what, other.type_label()))),
        }
    }

    fn as_int(&self, reg: Reg) -> Result<i64, VmError> {
        match self.reg_get(reg) {
            Value::Int(n) => Ok(*n),
            other => Err(VmError::TypeError {
                expected: "Int",
                got: other.type_name().to_string(),
            }),
        }
    }

    /// Call a Function or Closure value from inside an instruction — the calls
    /// `$>`, `$|`, `$<`, `$^` and their string-splitting forms make.
    ///
    /// Pushes the callee's frame exactly as `CallDynamic` does and runs the same
    /// dispatch loop down to it (`exec`). It used to hand the call to a second
    /// interpreter loop that knew 96 of the instructions and skipped the other
    /// 49, so a split, a slice, a format, a `??` over a range, a `$!` or a `!?`
    /// inside the callee all answered `##_` without an error (ZYVM-004). There
    /// is one loop now; an instruction added to it is added everywhere.
    ///
    /// The arguments come as an array, not a `Vec`: every operator passes one or
    /// two, and a `Vec` was a heap allocation per element of the collection.
    /// Push the frame of a call of function `func_idx` with `args`, moved in, its
    /// result going to `dst` of the caller — which must already hold the ip to
    /// come back to. Returns the new base and the callee. The checks are
    /// `CallDynamic`'s, in its order and words, past the callable one that
    /// `HofItems` made: the arity, the depth (GLB-133). Used by `HofNext`, so `$>`, `$|` and `$<` call their
    /// lambda on the VM's frames instead of re-entering `exec`.
    fn enter_callable<const N: usize>(
        &mut self,
        program: &CompiledProgram,
        func_idx: FuncIdx,
        upvalues: Option<Rc<Items<Value>>>,
        args: [Value; N],
        dst: Reg,
    ) -> Result<(usize, FuncIdx), VmError> {
        let Some(chunk) = program.functions.get(func_idx as usize) else {
            return Err(VmError::UndefinedFunction(func_idx));
        };
        let num_params = chunk.num_params as usize;
        let num_regs = chunk.num_registers as usize;
        if N != num_params {
            return Err(VmError::Generic(format!(
                "lambda expects {} arguments, got {}", num_params, N)));
        }
        if self.frame_stack.len() > zymbol_common::depth::MAX_ACTIVE_CALLS {
            return Err(VmError::Generic(zymbol_common::depth::exceeded_message()));
        }
        if let Some(m) = zymbol_common::memory::pending().then(zymbol_common::memory::take_pending).flatten() {
            return Err(VmError::Generic(m));
        }
        let new_base = self.value_stack.len();
        grow_regs(&mut self.value_stack, new_base + num_regs);
        for (i, v) in args.into_iter().enumerate() {
            // SAFETY: i < N == num_params <= num_regs, inside what was just resized.
            unsafe { std::ptr::write(self.value_stack.get_unchecked_mut(new_base + i), v); }
        }
        if let Some(uvs) = upvalues {
            for (i, uv) in uvs.iter().enumerate() {
                let slot = new_base + num_params + i;
                if slot < new_base + num_regs {
                    unsafe { std::ptr::write(self.value_stack.get_unchecked_mut(slot), uv.clone()); }
                }
            }
        }
        self.forget_destroyed_from(new_base);
        zymbol_common::count::call();
        push_frame(&mut self.frame_stack, FrameInfo {
            base: new_base as u32,
            ip: 0,
            chunk_idx: func_idx,
            return_reg: dst,
            catch_ip: u32::MAX,
            error: None,
            writeback: None,
        });
        Ok((new_base, func_idx))
    }

    /// Call a two-parameter function that `chunk_is_pure` accepted, without a
    /// frame and without re-entering `exec` (option B, decided by the author
    /// on 2026-10-17): what `$^` does with a comparator such as
    /// `(a, b -> a < b)`. Everything that can be seen is `call_callable`'s —
    /// the depth check, the count of the call and of each step, the value, the
    /// error, and where the error is reported — and each instruction is the
    /// same code `exec` runs (`cmp_order`, `cmp_direct`, `vm_index_get`,
    /// `vm_field_get`, `vm_len`). Only the frame is gone. The caller checked
    /// that it is a function or a closure of two parameters.
    fn call_pure(
        &mut self,
        program: &CompiledProgram,
        func_idx: FuncIdx,
        callable: &Value,
        a: &Value,
        b: &Value,
    ) -> Result<Value, Box<VmError>> {
        if self.frame_stack.len() > zymbol_common::depth::MAX_ACTIVE_CALLS
            || zymbol_common::depth::stack_nearly_spent()
        {
            return Err(Box::new(VmError::Generic(zymbol_common::depth::exceeded_message())));
        }
        if let Some(m) = zymbol_common::memory::pending().then(zymbol_common::memory::take_pending).flatten() {
            return Err(Box::new(VmError::Generic(m)));
        }
        let chunk = &program.functions[func_idx as usize];
        let n = chunk.num_registers as usize;
        // The registers are kept from one comparison to the next and hold
        // nothing that owns memory between them (see the end): they are
        // resized only when the comparator changes, and written as `exec`
        // writes them, without the drop glue of what was there.
        let mut regs = mem::take(&mut self.pure_regs);
        if regs.len() != n {
            truncate_regs(&mut regs, 0);
            grow_regs(&mut regs, n);
        }
        // The two parameters are read where they are, borrowed from the items
        // being sorted (`rd` below); their registers are never written.
        if let Value::Closure(_, _, upvalues) = callable {
            for (i, uv) in upvalues.iter().enumerate() {
                if let Some(slot) = regs.get_mut(2 + i) { put_reg(slot, uv.clone()); }
            }
        }
        zymbol_common::count::call();
        let (caller_ip, caller_chunk) = (self.cur_ip, self.cur_chunk);
        let mut outcome: Result<Value, VmError> = Ok(Value::Unit);
        for (k, ins) in chunk.instructions.iter().enumerate() {
            self.cur_ip = k as u32;
            self.cur_chunk = func_idx;
            zymbol_common::count::step();
            let rd = |r: Reg| -> &Value {
                match r { 0 => a, 1 => b, _ => &regs[r as usize] }
            };
            let ord = |x: Reg, y: Reg, op: &str| -> Result<i32, VmError> {
                let (x, y) = (rd(x), rd(y));
                cmp_order(x, y).ok_or_else(|| cmp_order_error(x, y, op))
            };
            let step: Result<(Reg, Value), VmError> = match *ins {
                Instruction::Return(src) => {
                    outcome = Ok(match src {
                        0 | 1 => rd(src).clone(),
                        _ => mem::replace(&mut regs[src as usize], Value::Unit),
                    });
                    break;
                }
                Instruction::LoadInt(d, n) => Ok((d, Value::Int(n))),
                Instruction::LoadFloat(d, n) => Ok((d, Value::Float(n))),
                Instruction::LoadBool(d, v) => Ok((d, Value::Bool(v))),
                Instruction::LoadStr(d, idx) => Ok((d, Value::String(self.string_rcs[idx as usize].clone()))),
                Instruction::LoadChar(d, c) => Ok((d, Value::Char(c))),
                Instruction::LoadUnit(d) => Ok((d, Value::Unit)),
                Instruction::CopyReg(d, s) => Ok((d, rd(s).clone())),
                Instruction::CmpEq(d, x, y) => Ok((d, Value::Bool(cmp_direct(rd(x), rd(y)) == 0))),
                Instruction::CmpNe(d, x, y) => Ok((d, Value::Bool(cmp_direct(rd(x), rd(y)) != 0))),
                Instruction::CmpLt(d, x, y) => ord(x, y, "<").map(|r| (d, Value::Bool(ord_lt(r)))),
                Instruction::CmpLe(d, x, y) => ord(x, y, "<=").map(|r| (d, Value::Bool(ord_le(r)))),
                Instruction::CmpGt(d, x, y) => ord(x, y, ">").map(|r| (d, Value::Bool(ord_gt(r)))),
                Instruction::CmpGe(d, x, y) => ord(x, y, ">=").map(|r| (d, Value::Bool(ord_ge(r)))),
                Instruction::NamedTupleGet(d, s, field_idx) => {
                    vm_field_get(rd(s), &program.string_pool[field_idx as usize]).map(|v| (d, v))
                }
                Instruction::ArrayGet(d, s, i) => vm_index_get(rd(s), rd(i)).map(|v| (d, v)),
                Instruction::ArrayLen(d, s) => vm_len(rd(s)).map(|v| (d, v)),
                _ => unreachable!("chunk_is_pure accepted it"),
            };
            match step {
                // `chunk_is_pure` refused any body that writes a parameter.
                Ok((d, v)) => put_reg(&mut regs[d as usize], v),
                Err(e) => { outcome = Err(e); break; }
            }
        }
        // Nothing the comparator read stays alive here: an element held by a
        // scratch register would have a second owner, and the next write to
        // it would copy it.
        for v in regs.iter_mut() {
            if v.owns_memory() { *v = Value::Unit; }
        }
        // Where `call_callable` leaves it: back at the operator, unless the
        // error is on a line of the comparator's own (ZYVM-012).
        match &outcome {
            Err(_) if Self::line_at(program, self.cur_chunk, self.cur_ip) != 0 => {}
            _ => {
                self.cur_ip = caller_ip;
                self.cur_chunk = caller_chunk;
            }
        }
        self.pure_regs = regs;
        // Boxed: a `Result` the size of `VmError` was moved out on every
        // comparison, and the error is the rare way out.
        outcome.map_err(Box::new)
    }

    fn call_callable<const N: usize>(
        &mut self,
        callable: &Value,
        args: [Value; N],
        program: &CompiledProgram,
    ) -> Result<Value, VmError> {
        // Borrowed: the operators that call here hold the callable in a local
        // and used to clone it for every element or comparison (2026-10-17).
        let (func_idx, upvalues) = match callable {
            Value::Function(idx, _) => (*idx, None),
            Value::Closure(idx, _, upvalues) => (*idx, Some(upvalues)),
            other => return Err(VmError::TypeError { expected: "Function", got: other.type_name().to_string() }),
        };
        let Some(chunk) = program.functions.get(func_idx as usize) else {
            return Err(VmError::UndefinedFunction(func_idx));
        };
        let num_params = chunk.num_params as usize;
        let num_regs = chunk.num_registers as usize;
        // The count check CallDynamic makes (GLB-063), on the calls `$>`, `$|`,
        // `$<` and `$^` make: a named function of two parameters handed to `$>`
        // ran with Unit in the second and failed later, somewhere else.
        if args.len() != num_params {
            return Err(VmError::Generic(format!(
                "lambda expects {} arguments, got {}", num_params, args.len())));
        }
        // The calls `$>`, `$|`, `$<` and `$^` make count as any other (GLB-133),
        // and this is the path that re-enters the loop in Rust: the stack check
        // matters most here.
        if self.frame_stack.len() > zymbol_common::depth::MAX_ACTIVE_CALLS
            || zymbol_common::depth::stack_nearly_spent()
        {
            return Err(VmError::Generic(zymbol_common::depth::exceeded_message()));
        }
        if let Some(m) = zymbol_common::memory::pending().then(zymbol_common::memory::take_pending).flatten() {
            return Err(VmError::Generic(m));
        }

        let floor = self.frame_stack.len();
        let new_base = self.value_stack.len();
        grow_regs(&mut self.value_stack, new_base + num_regs);
        // Written over the `Unit` that `grow_regs` just put there, as `Call`
        // writes them: the assignment ran the drop glue of that `Unit`, out of
        // line, behind a bounds check — a fifth of `$^` with a comparator
        // (2026-10-17).
        for (i, v) in args.into_iter().enumerate() {
            // SAFETY: i < N == num_params <= num_regs (a chunk never has fewer
            // registers than parameters, ZYVM-030), inside what was just grown.
            unsafe { std::ptr::write(self.value_stack.get_unchecked_mut(new_base + i), v); }
        }
        if let Some(upvalues) = upvalues {
            for (i, uv) in upvalues.iter().enumerate() {
                let slot = num_params + i;
                if slot < num_regs {
                    // SAFETY: slot < num_regs, inside what was just grown.
                    unsafe { std::ptr::write(self.value_stack.get_unchecked_mut(new_base + slot), uv.clone()); }
                }
            }
        }
        self.forget_destroyed_from(new_base);
        zymbol_common::count::call();
        push_frame(&mut self.frame_stack, FrameInfo {
            base: new_base as u32,
            ip: 0,
            chunk_idx: func_idx,
            return_reg: 0,
            catch_ip: u32::MAX,
            error: None,
            writeback: None,
        });

        // The instruction that called: an error the operator raises after this
        // call has to be reported where the operator is, not inside the callee.
        let (caller_ip, caller_chunk) = (self.cur_ip, self.cur_chunk);
        let result = self.exec(program, floor);
        match &result {
            Ok(_) => {
                self.cur_ip = caller_ip;
                self.cur_chunk = caller_chunk;
            }
            // `exec` gives back its frames when it raises; one that left
            // through `?` may not have, and the operator must see its own stack.
            Err(_) => {
                // Raised where no line is — a lambda whose body is an
                // expression — the error is at the operator that called it,
                // as it would be for a call written in place (ZYVM-012).
                if Self::line_at(program, self.cur_chunk, self.cur_ip) == 0 {
                    self.cur_ip = caller_ip;
                    self.cur_chunk = caller_chunk;
                }
                if self.frame_stack.len() > floor {
                    let floor_base = self.frame_stack[floor].base as usize;
                    self.frame_stack.truncate(floor);
                    truncate_regs(&mut self.value_stack, floor_base);
                }
            }
        }
        result
    }
}

/// Functional update (`$~`) through an index path — mirrors the tree-walker's
/// `deep_update_value` over VM values. Steps are Int (1-based, negative counts
/// from the end) for arrays, tuples, and named tuples; a String step addresses
/// a named-tuple field by name. An empty remaining path replaces the value.
/// The tree-walker's refusal of `t[i] = val`, word for word.
///
/// Spelled once and quoted from here because `zyq consensus` compares text: two
/// engines that refuse the same program with different wording are still a
/// divergence. The tree-walker's copy is in
/// `zymbol-interpreter/src/variables.rs`.
fn tuple_immutable_msg(name: &str) -> String {
    format!(
        "cannot modify tuple '{}': tuples are immutable\nhelp: use 'new = {}[i]$~ value' for a functional update",
        name, name
    )
}

/// The refusal of an absent dictionary key, spelled as the tree-walker spells
/// it (`zymbol-interpreter::variables::missing_key_msg`) — `zyq consensus`
/// compares text, and this engine used to say the least of the three: no list of
/// available keys at all.
/// The refusal of a positional address on a dictionary, spelled as the
/// tree-walker spells it (`collection_ops::dict_not_positional`).
///
/// Decision 11 withdrew `d[2]`, and the reasoning covers the whole family: in a
/// mutable dictionary a position is not a stable address. A positional WRITE is
/// strictly worse than a positional read, since it corrupts data rather than
/// returning the wrong value.
/// Which of the two range operators is asking, so the refusal is worded the way
/// the tree-walker words that operation.
#[derive(Clone, Copy)]
enum RangeUse { Slice, Remove }

/// Normalize a written `lo..hi` into the 0-based half-open pair, refusing what
/// the tree-walker refuses.
///
/// Strict (D2 revoked by the author, 2026-09-20). The VM clamped with
/// `.max(0).min(len)` and `.max(lo)`, so `[1, 2]$[1..9]` answered `[1, 2]` and
/// `[1, 2, 3]$[3..1]` answered `[]` — a bound the program computed wrong came
/// back as a plausible collection, and nothing said so. The numbers in the
/// message are the ones the reader WROTE, not these offsets (GLB-047).
/// A slice, once its written bounds have been read: ascending gives the 0-based
/// half-open pair, descending gives the 1-based inclusive pair to walk backwards.
///
/// D3 (step 4.4): `a$[3..1]` BUILDS, by reversing — it is the only reversal the
/// language has, since `$^-` sorts. Only the direction is read this way; a bound
/// outside the collection is still refused, and a COUNT never reverses, which is
/// why `$[i:n]` has its own instruction.
enum SliceSpan { Up(usize, usize), Down(i64, i64) }

/// `coll$[start:count]` — a count is a quantity, never a direction.
/// What a higher-order operator walks, and how the result is put back.
///
/// The loop's rule: what `@ e:v` hands over is what `v$> (e -> …)` transforms.
/// A DICTIONARY therefore yields its KEYS, exactly as `@ k:d` does (decision 8).
/// Mirrors `hof_items` in the tree-walker.
fn hof_items(collection: &Value) -> Option<Vec<Value>> {
    match collection {
        Value::Array(a) => Some(a.as_ref().to_vec()),
        Value::Tuple(t) => Some(t.as_ref().to_vec()),
        Value::String(s) => Some(s.chars().map(Value::Char).collect()),
        Value::NamedTuple(f) => Some(f.iter().map(|(k, _)| Value::String(ZyStr::new(k.clone()))).collect()),
        _ => None,
    }
}

/// Rebuild the shape the elements came from. Keys walked out of a dictionary
/// are a list once they are out, so that case answers an array.
fn hof_rebuild(original: &Value, items: Vec<Value>) -> Value {
    match original {
        Value::Tuple(_) => Value::Tuple(Rc::new(Items::from(items))),
        Value::String(_) => {
            if items.iter().all(|v| matches!(v, Value::Char(_) | Value::String(_))) {
                let mut out = String::new();
                for v in &items {
                    match v {
                        Value::Char(c) => out.push(*c),
                        Value::String(s) => out.push_str(s.as_ref()),
                        _ => unreachable!(),
                    }
                }
                Value::String(ZyStr::new(out))
            } else {
                Value::Array(Rc::new(Items::from(items)))
            }
        }
        _ => Value::Array(Rc::new(Items::from(items))),
    }
}

fn count_span(lo: i64, n: i64, len: usize) -> Result<(usize, usize), VmError> {
    let l = len as i64;
    let start = if lo == 0 { 0 } else if lo < 0 { l + lo } else { lo - 1 };
    if n < 0 {
        return Err(VmError::IndexMsg(format!("slice count must be non-negative, got {}", n)));
    }
    let end = start.saturating_add(n);
    if start < 0 || start > l || end > l {
        return Err(VmError::IndexMsg(format!(
            "slice indices out of bounds: [{}:{}] for collection of length {}", lo, n, len)));
    }
    Ok((start as usize, end as usize))
}

/// `s$[lo..hi]` on a text: the one rule, whichever instruction the compiler
/// chose for it (ZYVM-026).
///
/// Borrowed and then copied, the piece and never the text: it used to collect
/// the whole text into a `Vec<char>` to cut it (GLB-130).
fn str_slice(s: &ZyStr, lo: i64, hi: i64) -> Result<String, VmError> {
    Ok(match slice_span(lo, hi, s.char_len())? {
        SliceSpan::Up(a, b) => zy_char_range(s, a, b).to_string(),
        // Positions `a` down to `b`, 1-based: the range [b, a] read backwards.
        SliceSpan::Down(a, b) => zy_char_range(s, (b - 1) as usize, a as usize).chars().rev().collect(),
    })
}

/// `s$[lo:n]` on a text, by the same rule as a collection's (`count_span`).
fn str_slice_count(s: &ZyStr, lo: i64, n: i64) -> Result<String, VmError> {
    let (x, y) = count_span(lo, n, s.char_len())?;
    Ok(zy_char_range(s, x, y).to_string())
}

/// Characters `a..b` of a text: by bytes when the text knows it is ASCII —
/// no walk at all (PERF-05 b) — and from the nearest crumb otherwise
/// (GLB-139).
fn zy_char_range(s: &ZyStr, a: usize, b: usize) -> &str {
    if s.is_ascii_text() {
        &s.as_str()[a..b]
    } else {
        &s.as_str()[s.char_byte(a)..s.char_byte(b)]
    }
}

fn slice_span(lo: i64, hi: i64, len: usize) -> Result<SliceSpan, VmError> {
    let l = len as i64;
    let lo_pos = if lo == 0 { 1 } else if lo < 0 { l + lo + 1 } else { lo };
    let hi_pos = if hi < 0 { l + hi + 1 } else { hi };
    if lo_pos > hi_pos && hi_pos >= 1 && lo_pos <= l {
        return Ok(SliceSpan::Down(lo_pos, hi_pos));
    }
    let (a, b) = range_bounds(lo, hi, len, RangeUse::Slice)?;
    Ok(SliceSpan::Up(a, b))
}

/// `$-[a..b]` and `$-[a:n]` on the value where it is, with bounds already
/// checked against it: an array or a tuple with one owner closes the gap and
/// copies nothing (BUG-ZYE-014). A dictionary has no positions to remove, and
/// anything else is not a collection.
fn remove_run_in(slot: &mut Value, lo: usize, hi: usize) -> Result<(), VmError> {
    match slot {
        Value::Array(rc_arr) => {
            if lo <= hi && hi <= rc_arr.len() && lo < hi {
                zymbol_common::count::make_mut(rc_arr).drain(lo..hi);
            }
            Ok(())
        }
        Value::Tuple(rc_tup) => {
            if lo <= hi && hi <= rc_tup.len() && lo < hi {
                zymbol_common::count::make_mut(rc_tup).drain(lo..hi);
            }
            Ok(())
        }
        Value::NamedTuple(rc_nt) => {
            let first = rc_nt.first().map(|(k, _)| k.clone());
            Err(VmError::TypeMsg(dict_not_positional("d$-[a..b]", first.as_deref())))
        }
        Value::String(st) => {
            if lo < hi && hi <= st.char_len() {
                st.remove_chars(lo, hi);
            }
            Ok(())
        }
        other => Err(VmError::TypeMsg(format!("$-[..] requires an array, tuple, or string, got {}", other.type_label()))),
    }
}

fn range_bounds(lo: i64, hi: i64, len: usize, use_: RangeUse) -> Result<(usize, usize), VmError> {
    let l = len as i64;
    let lo_n = if lo == 0 { 0 } else if lo < 0 { l + lo } else { lo - 1 };
    let hi_n = if hi < 0 { l + hi + 1 } else { hi };
    if lo_n < 0 || hi_n < 0 || lo_n > l || hi_n > l {
        return Err(VmError::IndexMsg(match use_ {
            RangeUse::Slice => format!(
                "slice indices out of bounds: [{}..{}] for collection of length {}", lo, hi, len),
            RangeUse::Remove => format!(
                "$-[{}..{}] out of bounds for collection of length {}", lo, hi, len),
        }));
    }
    if lo_n > hi_n {
        return Err(VmError::IndexMsg(match use_ {
            RangeUse::Slice => format!("slice start ({}) cannot be greater than end ({})", lo, hi),
            RangeUse::Remove => format!(
                "$-[start..end]: start ({}) cannot be greater than end ({})", lo, hi),
        }));
    }
    Ok((lo_n as usize, hi_n as usize))
}

fn dict_not_positional(op: &str, first_key: Option<&str>) -> String {
    let k = first_key.unwrap_or("clave");
    format!(
        "a dictionary is addressed by key, not by position: `{}` has no meaning here\nhelp: use the key — d[\"{}\"], d[\"{}\"]$~ value, d$-[\"{}\"] — because adding a key changes what sits at each position",
        op, k, k, k
    )
}

fn missing_key_msg(key: &str, available: &[String]) -> String {
    if available.is_empty() {
        format!("no key '{}' in dictionary — it is empty", key)
    } else {
        format!("no key '{}' in dictionary — available: {}", key, available.join(", "))
    }
}

/// Write `new_val` at `path` inside `col`, in place.
///
/// Every check happens on the way down, before the single write at the end of
/// the path, so a failure leaves `col` exactly as it was. It used to take the
/// collection by value and hand back a new one: a failure half way dropped it,
/// which was harmless only because every caller wrote into a COPY — and that
/// copy is why `t[i]$~ v` cost the whole collection, on a plain local too
/// (ZYVM-013).
///
/// `single` is true only for a one-step write — `a[i]\u{24}~ v`. The tree-walker
/// words that one after the collection (`array update index must be an
/// integer`) and a longer path after the step (`a navigation step is a
/// position (Int) or a dictionary key (String)`), and the two are not the same
/// sentence (step 4.3).
/// Why `base$+ element` is refused, if it is.
fn append_refusal(base: &Value, element: &Value) -> Option<VmError> {
    Some(match (base, element) {
        (Value::Array(_) | Value::Tuple(_), _) => return None,
        (Value::String(_), Value::String(_) | Value::Char(_)) => return None,
        // Strict (D2 revoked, 2026-09-20): a string is made of characters, so
        // `$+` takes a Char or a String and nothing else. Writing whatever
        // `Display` produced turned `"ab"$+ 5` into `ab5` — the juxtaposition
        // of the language smuggled in through an append, which the tree-walker
        // has always refused.
        (Value::String(_), other) => VmError::TypeMsg(format!(
            "$+ on string requires char or string element, got {}",
            other.type_label()
        )),
        // A dictionary is addressed by key, so an append has no name to give
        // what it adds. Worded as the tree-walker words it rather than as a
        // generic "unsupported".
        (Value::NamedTuple(_), _) => VmError::TypeMsg(
            "$+ is not supported on named tuples — no field name available".to_string()),
        (other, _) => VmError::TypeMsg(format!(
            "cannot append to {} - only arrays, tuples, and strings support $+", other.type_label())),
    })
}

/// The place `path` leads to inside `col`, when nothing but `col` holds any
/// collection on the way: writing there is then seen by nobody else, and copies
/// nothing. `None` otherwise, and for a path that leads nowhere.
fn place_in<'a>(col: &'a mut Value, path: &[Value]) -> Option<&'a mut Value> {
    let Some((step, rest)) = path.split_first() else { return Some(col) };
    let at = |len: usize| match step {
        Value::Int(n) if *n > 0 => usize::try_from(*n - 1).ok(),
        Value::Int(n) => usize::try_from(i64::try_from(len).ok()?.checked_add(*n)?).ok().filter(|_| *n < 0),
        _ => None,
    };
    let inner = match col {
        Value::Array(rc) | Value::Tuple(rc) => {
            let i = at(rc.len())?;
            Rc::get_mut(rc)?.get_mut(i)?
        }
        Value::NamedTuple(rc) => match step {
            Value::String(name) => Rc::get_mut(rc)?.get_mut(name.as_str())?,
            _ => return None,
        },
        _ => return None,
    };
    place_in(inner, rest)
}

fn vm_deep_set_in(col: &mut Value, path: &[Value], new_val: Value, single: bool) -> Result<(), VmError> {
    let Some((step, rest)) = path.split_first() else {
        *col = new_val;
        return Ok(());
    };
    fn resolve(idx: i64, len: usize, container: &'static str) -> Result<usize, VmError> {
        if idx == 0 {
            return Err(VmError::IndexZero);
        }
        let i = if idx < 0 { len as i64 + idx } else { idx - 1 };
        if i < 0 || i as usize >= len {
            return Err(VmError::IndexOutOfBounds { index: idx, length: len, container });
        }
        Ok(i as usize)
    }
    fn int_step_of(step: &Value, single: bool, container: &str) -> Result<i64, VmError> {
        match step {
            Value::Int(n) => Ok(*n),
            other if single => Err(VmError::TypeMsg(format!(
                "{} update index must be an integer, got {}", container, other.type_label()))),
            // The tree-walker's words for a step that is neither (step 3.5b).
            other => Err(VmError::TypeMsg(format!(
                "a navigation step is a position (Int) or a dictionary key (String), got {}",
                other.type_label()))),
        }
    }
    match col {
        Value::Array(rc) => {
            let i = resolve(int_step_of(step, single, "array")?, rc.len(), "array")?;
            vm_deep_set_in(&mut zymbol_common::count::make_mut(rc)[i], rest, new_val, false)
        }
        Value::Tuple(rc) => {
            let i = resolve(int_step_of(step, single, "tuple")?, rc.len(), "tuple")?;
            vm_deep_set_in(&mut zymbol_common::count::make_mut(rc)[i], rest, new_val, false)
        }
        // A string IS an array of characters, and is addressed like one
        // (decided 2026-09-22). Only a char or a string may be written, the
        // same rule `$+ on string requires char or string element` states.
        // It is a LEAF: there is nothing inside a character to descend into.
        Value::String(st) => {
            let i = resolve(int_step_of(step, single, "string")?, st.char_len(), "string")?;
            if !rest.is_empty() {
                // The step landed on a character, and there is nothing inside
                // one to descend into — the read path's sentence.
                return Err(VmError::TypeMsg(
                    "cannot index into Char — expected array, tuple, or string".to_string()));
            }
            let piece = match &new_val {
                Value::Char(c) => c.to_string(),
                Value::String(s2) => s2.as_ref().to_string(),
                other => return Err(VmError::TypeMsg(format!(
                    "$~ on string requires char or string value, got {}", other.type_label()))),
            };
            // One character for one of the same width is written where the
            // text is, when nothing else holds it (B-2): a byte loop over a
            // buffer was quadratic, copying the whole text for each byte.
            let mut one = piece.chars();
            if let (Some(c), None) = (one.next(), one.next()) {
                if st.set_char_in_place(i, c) {
                    return Ok(());
                }
            }
            let (from, to) = (st.char_byte(i), st.char_byte(i + 1));
            let mut out = String::with_capacity(st.len() + piece.len());
            out.push_str(&st.as_str()[..from]);
            out.push_str(&piece);
            out.push_str(&st.as_str()[to..]);
            *col = Value::String(ZyStr::new(out));
            Ok(())
        }
        Value::NamedTuple(rc) => {
            match step {
                Value::String(name) => match rc.get_index_of(name.as_str()) {
                    Some(i) => vm_deep_set_in(&mut zymbol_common::count::make_mut_dict(rc)[i], rest, new_val, false),
                    // A key that is not there gets ADDED, as it does in Python.
                    // The array refuses the same move (decision 13) and the two
                    // are not inconsistent: an array is addressed by POSITION,
                    // so writing past the end leaves a hole; a dictionary is
                    // addressed by KEY and has no holes to leave.
                    //
                    // Only as the LAST step: a path that goes on past a key
                    // that is not there fails as reading it fails, `##Key`
                    // with the keys there are (COLLECTIONS.md, "An absent key
                    // is `##Key`"). It walked on into a `Unit` it made, and
                    // said "cannot index into Unit" (GLB-141).
                    None if !rest.is_empty() => {
                        let available: Vec<String> = rc.keys().cloned().collect();
                        Err(VmError::KeyMsg(missing_key_msg(name.as_str(), &available)))
                    }
                    None => {
                        let mut fresh = Value::Unit;
                        vm_deep_set_in(&mut fresh, rest, new_val, false)?;
                        zymbol_common::count::make_mut_dict(rc).insert(name.as_str().to_string(), fresh);
                        Ok(())
                    }
                },
                // A positional WRITE corrupts data rather than returning the
                // wrong value: strictly worse than the positional read that
                // decision 11 withdrew.
                //
                // Inside a navigation the words are the navigation's, as the
                // tree-walker and zyjs give them: `d[n>…]$~ value`, and for a
                // step that is neither Int nor String the navigation-step
                // sentence (step P4-3).
                Value::Int(_) if !single => {
                    let first = rc.first().map(|(k, _)| k.clone());
                    Err(VmError::TypeMsg(dict_not_positional(
                        "d[n>…]$~ value", first.as_deref())))
                }
                other if !single => Err(VmError::TypeMsg(format!(
                    "a navigation step is a position (Int) or a dictionary key (String), got {}",
                    other.type_label()))),
                _ => {
                    let first = rc.first().map(|(k, _)| k.clone());
                    Err(VmError::TypeMsg(dict_not_positional(
                        "d[n]$~ value", first.as_deref())))
                }
            }
        }
        // A step that lands on something that is not a collection fails for the
        // same reason READING it does, so it says what the read says (GLB-045,
        // decided 2026-09-22). `single` keeps the other case apart: there the
        // receiver itself is not a collection, and naming `$~` is what helps.
        other if !single => Err(VmError::TypeMsg(format!(
            "cannot index into {} — expected array, tuple, or string",
            other.type_label()
        ))),
        other => Err(VmError::TypeMsg(format!(
            "$~ writes into a collection, and this is {}\nhelp: use a[1]$~ v on an array or tuple, d[\"key\"]$~ v on a #(…)",
            other.type_label()
        ))),
    }
}

fn vm_extract_pos(val: Value) -> (Option<u16>, Option<u16>, i64, Option<i64>, Option<i64>) {
    let items = match val {
        Value::Tuple(v) => (*v).clone(),
        _ => return (None, None, 0, None, None),
    };
    // Variable-based mode: >>~ pos > items compiles as MakeTuple([r_pos]) wrapping the
    // dense tuple. Unwrap one level when the outer tuple holds a single inner tuple.
    if items.len() == 1 {
        if let Value::Tuple(_) = &items[0] {
            return vm_extract_pos(items.into_iter().next().unwrap());
        }
    }
    let get_int = |i: usize| -> Option<i64> {
        match items.get(i) {
            Some(Value::Int(n)) => Some(*n),
            _ => None, // Unit or absent = None
        }
    };
    let fila = get_int(0).map(|n| n as u16);
    let col  = get_int(1).map(|n| n as u16);
    let bks  = get_int(2).unwrap_or(0);
    let fg   = get_int(3);
    let bg   = get_int(4);
    (fila, col, bks, fg, bg)
}

/// The order `$^+`/`$^-` sort in: the tree-walker's `natural_cmp`. Texts and
/// characters by code point (D-05, v0.0.12), never by the numeric reading of
/// `<`, which is not a total order (D-07). `Equal` for anything else is NaN
/// only: kinds with no order between them are refused beforehand by
/// [`vm_natural_unordered`].
fn vm_natural_cmp(a: &Value, b: &Value) -> std::cmp::Ordering {
    match (a, b) {
        (Value::Int(x), Value::Int(y))       => x.cmp(y),
        (Value::Float(x), Value::Float(y))   => x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal),
        (Value::Int(x), Value::Float(y))     => num::cmp_int_float(*x, *y).unwrap_or(std::cmp::Ordering::Equal),
        (Value::Float(x), Value::Int(y))     => num::cmp_int_float(*y, *x).unwrap_or(std::cmp::Ordering::Equal).reverse(),
        (Value::String(x), Value::String(y)) => x.cmp(y),
        (Value::Char(x), Value::Char(y))     => x.cmp(y),
        (Value::Bool(x), Value::Bool(y))     => x.cmp(y),
        _                                    => std::cmp::Ordering::Equal,
    }
}

/// The kinds `$^+`/`$^-` order among themselves: the tree-walker's `natural_kind`.
fn vm_natural_kind(v: &Value) -> Option<u8> {
    match v {
        Value::Int(_) | Value::Float(_) => Some(0),
        Value::String(_) => Some(1),
        Value::Char(_) => Some(2),
        Value::Bool(_) => Some(3),
        _ => None,
    }
}

/// The first pair with no natural order between them: the tree-walker's
/// `natural_unordered`, pair for pair (D-08, v0.0.12).
fn vm_natural_unordered(items: &[Value]) -> Option<(&Value, &Value)> {
    let first = items.first()?;
    let kind = vm_natural_kind(first);
    for other in &items[1..] {
        if kind.is_none() || vm_natural_kind(other) != kind {
            return Some((first, other));
        }
    }
    None
}

/// The parts of `s` cut by `sep` (a Char or a String, checked by the caller),
/// for the fused split instructions. It looks for the pending `##Memory` as it
/// goes and gives up with its message (D-35), as `StrSplit` does.
fn split_parts(s: &ZyStr, sep: &Value) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut push = |p: &str| -> Result<(), String> {
        out.push(p.to_string());
        zymbol_common::memory::within(out.len())
    };
    match sep {
        Value::Char(c) => s.split(*c).try_for_each(&mut push)?,
        Value::String(sep_s) => s.split(sep_s.as_str()).try_for_each(&mut push)?,
        _ => unreachable!("the caller checked the delimiter"),
    }
    Ok(out)
}

/// `$/` as values: each part a `ZyStr`, looking for the pending `##Memory` as
/// it goes, as [`split_parts`] does.
fn split_values(s: &ZyStr, sep: &Value) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    let mut push = |p: &str| -> Result<(), String> {
        out.push(Value::String(ZyStr::from_str_ref(p)));
        zymbol_common::memory::within(out.len())
    };
    match sep {
        Value::Char(c) => s.split(*c).try_for_each(&mut push)?,
        Value::String(sep_s) => s.split(sep_s.as_str()).try_for_each(&mut push)?,
        _ => unreachable!("the caller checked the delimiter"),
    }
    Ok(out)
}
