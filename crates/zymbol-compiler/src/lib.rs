//! AST → Bytecode compiler for Zymbol-Lang (Sprint 4A)
//!
//! Scope: literals, variables, arithmetic, if/else, loops (range/while/infinite), output.
//! Functions and arrays are compiled as stubs (Fase 4B / 4C).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use thiserror::Error;
use zymbol_ast::{
    Block, Expr, LiteralExpr, Statement,
    Output, IfStmt, Loop, Break, Continue,
    FunctionDecl, LambdaBody,
    TryStmt, FormatKind, PrecisionOp,
    DestructureAssign, DestructureItem, DestructurePattern,
    DeepIndexExpr, FlatExtractExpr, StructuredExtractExpr,
    InputPrompt, InputCast,
};
use zymbol_lexer::StringPart;
use zymbol_ast::{AssignSugar, HotAnchor, HotNeutral};
use zymbol_ast::Pattern;
use zymbol_ast::BasePrefix;
use zymbol_ast::CastKind;
use zymbol_bytecode::{BuildPart, Chunk, CompiledProgram, FuncIdx, InputKind, Instruction, Label, Reg, SrcPos, StrIdx};
use zymbol_common::{BinaryOp, Literal, UnaryOp};

// ──────────────────────────────────────────────────────────────────────────────
// Simple static types for type-directed code generation
// ──────────────────────────────────────────────────────────────────────────────

/// What a TEMPORARY is certain to hold: a literal, a comparison, a `/`, a text put
/// together. Never what a variable held when it was last written: a loop comes
/// back with another type, a branch leaves another, and `m = f(x)` has none, so
/// `m = 1.5  m = f(9007199254740993)` had `m * 1` computed as a Float, and
/// `m = "ab"  m = f([1, 2])` refused `m$[1..1]` (GLB-194).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StaticType {
    Int,
    Float,
    Bool,
    String,
    Char,
    Unknown,
}


// ──────────────────────────────────────────────────────────────────────────────
// Error
// ──────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Error)]
pub enum CompileError {
    #[error("too many registers (>65535) in function '{0}'")]
    TooManyRegisters(String),
    #[error("undefined variable '{0}'")]
    UndefinedVariable(String),
    #[error("unsupported construct: {0}")]
    Unsupported(String),
    #[error("module not found: {0}")]
    ModuleNotFound(String),
    #[error("break outside loop")]
    BreakOutsideLoop,
    #[error("continue outside loop")]
    ContinueOutsideLoop,
    #[error("E004: Circular import detected: module '{0}' is already being loaded")]
    CircularImport(String),
    /// Module had parse errors; the message includes count + per-diagnostic lines.
    #[error("failed to parse module: {0}")]
    ModuleParse(String),
    /// A known alias, an unknown constant. Carries the tree-walker's wording so
    /// the two engines answer the same thing (GLB-009).
    #[error("Module '{0}' has no constant '{1}'. Available constants: {2}")]
    ModuleHasNoConstant(String, String, String),
}

// ──────────────────────────────────────────────────────────────────────────────
// Loop context (for break/continue patching)
// ──────────────────────────────────────────────────────────────────────────────

struct LoopCtx {
    /// Instruction positions of `Jump(0)` placeholders that need patching to loop_end
    break_patches: Vec<usize>,
    /// Instruction positions of `Jump(0)` placeholders for `@>` (continue).
    /// Resolved to: loop_start (infinite/while) or increment label (range/foreach).
    continue_patches: Vec<usize>,
    /// Optional label for this loop (from `@ @label { }` syntax)
    label: Option<String>,
    /// How many `!?` were open when the loop began. An `@!` or `@>` aimed at
    /// this loop leaves every `!?` above that depth, and owes each one its exit.
    try_depth: usize,
}

// ──────────────────────────────────────────────────────────────────────────────
// Try context (GLB-010)
// ──────────────────────────────────────────────────────────────────────────────

/// Which part of a `!?` the code being compiled sits in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TryRegion {
    /// The `!?` body: its handler is armed.
    Body,
    /// A `:!` clause that matched: the error is handled, and while there is a
    /// `:>` a guard handler is armed so a failing clause still reaches it.
    Catch,
    /// The `:>`: an error may be pending, and it leaves when the `:>` does.
    Finally,
}

/// One `!?` the compiler is inside, innermost last.
///
/// This replaced `pending_finally`, a list of blocks that lived on the
/// `Compiler` and not on the function being compiled — so a lambda written
/// inside a `!?` with `:>` emitted that `:>` before its own `<~`, and a lambda
/// written inside a `:>` could not return at all. A lambda is a function, and
/// gets a context of its own.
///
/// A `:>` is emitted inline where the normal path falls into it, which is enough
/// for code that falls off the end of the `!?` and nothing else: a `<~`, an `@!`
/// or an `@>` jumps over those instructions (BUG-ZYB-010). So every jump that
/// leaves a `!?` early emits, innermost first, what leaving it owes — see
/// `emit_try_exits`.
#[derive(Clone)]
struct TryCtx {
    region: TryRegion,
    /// The register this `!?` saves the outer handler in; also the tag of the
    /// error it may be carrying.
    save: Reg,
    /// The guard armed around a clause when there is a `:>`, and its tag.
    guard: Option<Reg>,
    /// The guard armed around the `:>` itself, in the copy an error can be
    /// pending in: a cleanup that fails must not replace that error (D-07).
    cleanup: Option<Reg>,
    finally: Option<std::rc::Rc<zymbol_ast::Block>>,
    /// The `_err` in view where the `!?` stands, which is the one its `:>` reads.
    outer_err: Option<Reg>,
}

// ──────────────────────────────────────────────────────────────────────────────
// Function compilation context
// ──────────────────────────────────────────────────────────────────────────────

/// Where an edit whose result goes back into its own receiver writes.
#[derive(Clone, Copy)]
enum Receiver {
    /// Into a copy: the receiver must not change (`u = t[i]$~ v`).
    Copy,
    /// Into the variable's own register: nothing else holds the collection —
    /// except, in a script's body, the mirror slot every file variable is
    /// written back to. That one is detached for the edit and written again
    /// after it, like module state.
    Own(Option<u16>),
    /// Into module state loaded for the edit: the slot is detached first.
    State(u16),
}

/// An edit of an element, computed up to the edit itself: what
/// `compile_element_value` leaves for the write to run.
#[derive(Default)]
struct ElementEdit {
    operands: Vec<Reg>,
    steps: Vec<Instruction>,
}

impl ElementEdit {
    /// `regs`, and what the edit still has to read.
    fn keeping(&self, regs: &[Reg]) -> Vec<Reg> {
        [regs, &self.operands].concat()
    }

    /// The place at `step` of `root` lets go of `elem`, and `elem` is edited.
    fn emit_before(&self, root: Reg, step: Reg, elem: Reg, deep: bool, ctx: &mut FunctionCtx) {
        if !self.steps.is_empty() {
            ctx.emit(Instruction::DetachAt(root, step, elem, deep));
            for step in &self.steps {
                ctx.emit(step.clone());
            }
        }
    }

    /// Once written, the register is not another owner of it: left there, the
    /// next edit of the same element would copy it.
    fn emit_after(&self, elem: Reg, ctx: &mut FunctionCtx) {
        if !self.steps.is_empty() {
            ctx.emit(Instruction::LoadUnit(elem));
        }
    }
}

/// `x$+ a$+ b`, the same way.
fn append_chain(value: &Expr) -> (&Expr, Vec<&Expr>) {
    let mut elements: Vec<&Expr> = Vec::new();
    let mut root = value.unwrap_group();
    while let Expr::CollectionAppend(ca) = root {
        elements.push(&ca.element);
        root = ca.collection.unwrap_group();
    }
    elements.reverse();
    (root, elements)
}

/// `x a b` is `((x a) b)`: what it starts from, and the parts in their order.
fn concat_chain(value: &Expr) -> (&Expr, Vec<&Expr>) {
    let mut parts: Vec<&Expr> = Vec::new();
    let mut root = value.unwrap_group();
    while let Expr::Binary(b) = root {
        if b.op != BinaryOp::Concat {
            break;
        }
        parts.push(&b.right);
        root = b.left.unwrap_group();
    }
    parts.reverse();
    (root, parts)
}

/// What `ZYMBOL_POISON_TEMPS` leaves in a temporary whose statement ended.
const POISON: i64 = 5_333_666_999;

struct FunctionCtx {
    /// Variable name → register index
    register_map: HashMap<String, Reg>,
    /// Register → static type (best-effort inference for code generation)
    reg_types: Vec<StaticType>,
    /// Next free register index
    next_reg: u16,
    /// Temporaries handed out to the statements being compiled and not yet
    /// given back, outermost statement first. A statement owns the ones from
    /// its own mark on (`compile_stmt`), and returns them when it ends.
    live_temps: Vec<Reg>,
    /// Temporaries whose statement has ended: `alloc_temp` hands these out
    /// before it takes a new register. Until 2026-10-10 it only ever advanced
    /// `next_reg`, so a frame held a register for every temporary its body had
    /// ever asked for, and each call prepared and tore down all of them — a
    /// function with 64 statements in a branch that never ran cost 2.8 times
    /// the same function with one (ZYVM-010).
    free_temps: Vec<Reg>,
    /// `ZYMBOL_POISON_TEMPS` is set: a temporary is overwritten with a value
    /// no program computes when its statement ends. Reusing a register is
    /// only sound if nothing reads it after that point and nothing counts on
    /// finding Unit in one it did not write; both show as this value in the
    /// output, where the same mistake without it shows as a plausible answer.
    poison_temps: bool,
    /// Emitted instructions
    instructions: Vec<Instruction>,
    /// Stack of loop contexts (innermost last)
    loop_stack: Vec<LoopCtx>,
    /// The `!?` statements being compiled, innermost last.
    try_stack: Vec<TryCtx>,
    /// The copies of a `:>` emitted because something is leaving — a `<~`, an
    /// `@!`, an `@>` — innermost last: where each sits in `try_stack`, and the
    /// jumps to its end. A jump written in that `:>` and aimed outside it only
    /// ends the copy: what was already leaving goes on (D-10).
    exit_copies: Vec<(usize, Vec<usize>)>,
    /// For each `:>` being compiled, the jumps to its end: a `<~` or a `$!!`
    /// written in it ends it (`leave_finally`).
    finally_ends: Vec<Vec<usize>>,
    /// The names that are functions where this body is written.
    functions_in_view: std::rc::Rc<HashSet<String>>,
    /// Name of this function (for error messages)
    name: String,
    /// The names `°` brought into being that are in scope: they live where
    /// their mark anchors them, not in the block that wrote it.
    hot: HashMap<String, HotVar>,
    /// Of those, the ones known to have a value at this point: every path here
    /// has passed their first use, or an assignment. Reading any other checks.
    sure: HashSet<String>,
    /// Names whose block has ended and whose register is still theirs. Only a
    /// first use asks: `@ i:1..3 { x = i }  @ i:1..3 { °x += i }` sums from 0.
    dead: HashSet<String>,
    /// The variables the statement being compiled writes through an output
    /// argument (`f(x<~)`). A read of one of them is pinned — copied to a
    /// temporary where it is evaluated — because a variable's register is read
    /// when the operator runs, and by then the call has written it back:
    /// `x + inc(x<~)` answered 16 where left to right is 6 (ZYVM-015).
    pinned: HashSet<String>,
    /// This function's parameters. A parameter is the function's own variable
    /// even when the module has state of the same name: reads always found its
    /// register first, and writes went to the module's slot — `f(datos) { datos
    /// = [0]  <~ datos }` returned the argument untouched and replaced the
    /// module's `datos` (ZYVM-018).
    params: HashSet<String>,
    /// Temporaries this statement loaded module state into, as (slot, register).
    /// Each holds a reference to the collection, and an edit in place needs to
    /// be its only owner: `tabla[k]$~ tabla[k] + 1` read the cell through a
    /// second load, and that temporary kept the whole table alive and shared.
    /// The ones the edit does not use are cleared just before it.
    state_temps: Vec<(u16, Reg)>,
    /// Temporaries holding an element read out of a collection, which may be a
    /// collection itself: `d.a[1]` leaves `d.a` in one. Same danger, same cure
    /// — see `let_go_of_operands`.
    elem_temps: Vec<Reg>,
    /// Source position of every emitted instruction, one entry per instruction.
    src: Vec<SrcPos>,
    /// The statement currently being compiled. `emit` stamps it onto whatever
    /// it emits, so an instruction can be traced back to the line that asked
    /// for it without threading a span through every compile_* function.
    cur_src: SrcPos,
    /// Names some `\` in this body ends. Their destruction is tracked at run
    /// time, and reading one checks it (ZYVM-005).
    destroyable: HashSet<String>,
    /// Temporaries that may hold a collection: a call has written its result
    /// into them, or a literal was built in them, and nothing has shown them
    /// to be a number since (ZYVM-022). `release_temps` clears them when their
    /// statement ends: a result used once and dropped — `big()$#` — stayed
    /// alive in its register until another temporary reused it, so two such
    /// calls in a row held two arrays where the tree-walker holds one. An
    /// arithmetic instruction that reads one takes it out: if it ran, what
    /// the register holds is a number, and clearing it would be a step for
    /// nothing — `acc + classify(i)` paid one a turn. Clearing every
    /// temporary of unknown type cost 18.7 % of the steps of `bench/big`;
    /// this costs 0.05 %.
    ///
    /// A literal is the same case (BUG-ZYE-011, 2026-12-07): `[(big, 1)]`
    /// builds the tuple in a temporary and pushes a second reference to it,
    /// so the temporary kept the tuple — and the array inside it — alive
    /// after the statement, and the first edit of that array, taken out of
    /// the tuple later, copied all of it.
    collection_temps: HashSet<Reg>,
}

/// A name brought into being by `°`.
struct HotVar {
    /// Holds `##_` until the first use has run — see `Instruction::HotInit`.
    born: Reg,
    /// How many loops are open where it lives: 0 is the frame itself.
    depth: usize,
}

/// What a block found when it began: see `FunctionCtx::save_scope`.
struct ScopeMark {
    names: HashSet<String>,
    sure: HashSet<String>,
    dead: HashSet<String>,
}

impl FunctionCtx {
    fn new(name: impl Into<String>) -> Self {
        Self {
            register_map: HashMap::new(),
            hot: HashMap::new(),
            sure: HashSet::new(),
            dead: HashSet::new(),
            pinned: HashSet::new(),
            params: HashSet::new(),
            state_temps: Vec::new(),
            elem_temps: Vec::new(),
            destroyable: HashSet::new(),
            collection_temps: HashSet::new(),
            reg_types: Vec::new(),
            next_reg: 0,
            live_temps: Vec::new(),
            free_temps: Vec::new(),
            poison_temps: std::env::var_os("ZYMBOL_POISON_TEMPS").is_some(),
            instructions: Vec::new(),
            src: Vec::new(),
            cur_src: SrcPos::default(),
            loop_stack: Vec::new(),
            try_stack: Vec::new(),
            exit_copies: Vec::new(),
            finally_ends: Vec::new(),
            functions_in_view: Default::default(),
            name: name.into(),
        }
    }

    /// `name` was a variable of a block that has ended, and is a function: it
    /// is the function again (GLB-198).
    fn function_again(&self, name: &str) -> bool {
        self.dead.contains(name) && self.functions_in_view.contains(name)
    }

    fn set_reg_type(&mut self, reg: Reg, ty: StaticType) {
        let idx = reg as usize;
        if self.reg_types.len() <= idx {
            self.reg_types.resize(idx + 1, StaticType::Unknown);
        }
        self.reg_types[idx] = ty;
    }

    fn get_reg_type(&self, reg: Reg) -> StaticType {
        self.reg_types.get(reg as usize).copied().unwrap_or(StaticType::Unknown)
    }

    /// Allocate a register for a named variable.
    /// If the variable already has a register, overwrite its binding (re-assignment).
    fn alloc_reg(&mut self, name: &str) -> Result<Reg, CompileError> {
        if let Some(&r) = self.register_map.get(name) {
            return Ok(r);
        }
        let r = self.next_reg;
        if r == u16::MAX {
            return Err(CompileError::TooManyRegisters(self.name.clone()));
        }
        self.register_map.insert(name.to_string(), r);
        self.next_reg += 1;
        Ok(r)
    }

    /// Allocate an anonymous temporary register (not bound to any variable).
    ///
    /// It belongs to the statement being compiled and is reused once that
    /// statement ends, so it holds whatever its last user left: a temporary is
    /// written before it is read, always. One that has to outlive its statement
    /// is not a temporary — bind it with `alloc_reg`.
    fn alloc_temp(&mut self) -> Result<Reg, CompileError> {
        let r = match self.free_temps.pop() {
            // What the previous user was known to hold says nothing about the
            // next one: a stale `String` here chose `StrLen` for an array.
            Some(r) => { self.set_reg_type(r, StaticType::Unknown); r }
            None => self.fresh_reg()?,
        };
        self.live_temps.push(r);
        Ok(r)
    }

    /// Where to put what an instruction makes of the collection in `operand`:
    /// over it, when it is a temporary this same expression took since
    /// `live_temps` was `mark` long. Nothing else reads it again, and writing
    /// there is what lets go of the collection without an instruction for it.
    /// Read what is known of `operand` first: from here on it is the result's.
    fn dst_over(&mut self, operand: Reg, mark: usize) -> Result<Reg, CompileError> {
        if !self.live_temps[mark..].contains(&operand) {
            return self.alloc_temp();
        }
        self.state_temps.retain(|&(_, r)| r != operand);
        self.elem_temps.retain(|&r| r != operand);
        self.collection_temps.remove(&operand);
        self.set_reg_type(operand, StaticType::Unknown);
        Ok(operand)
    }

    /// Two temporaries at `r` and `r + 1`, for the instructions that take one
    /// register and read the next (`ArraySlice`, `NavRangeCheck`…). Never from
    /// the pool: two registers given back separately are not neighbours.
    fn alloc_temp_pair(&mut self) -> Result<(Reg, Reg), CompileError> {
        let (lo, hi) = (self.fresh_reg()?, self.fresh_reg()?);
        self.live_temps.extend([lo, hi]);
        Ok((lo, hi))
    }

    fn fresh_reg(&mut self) -> Result<Reg, CompileError> {
        let r = self.next_reg;
        if r == u16::MAX {
            return Err(CompileError::TooManyRegisters(self.name.clone()));
        }
        self.next_reg += 1;
        Ok(r)
    }

    /// The statement that began when `live_temps` was `mark` long has ended:
    /// its temporaries can be handed out again. A register some name is bound
    /// to is skipped — it is a variable now, whatever allocated it.
    fn release_temps(&mut self, mark: usize) {
        let named: HashSet<Reg> = self.register_map.values().copied().collect();
        for r in self.live_temps.split_off(mark) {
            if named.contains(&r) {
                continue;
            }
            if self.poison_temps {
                self.emit(Instruction::LoadInt(r, POISON));
            } else if self.collection_temps.remove(&r) {
                // A call's result or a literal, perhaps a collection: let it go now.
                self.emit(Instruction::LoadUnit(r));
            }
            self.free_temps.push(r);
        }
    }

    /// An error has landed: the code from `begin` on stopped half way, and the
    /// instruction that would have let go of what it was reading never ran.
    /// The temporaries that code may have left holding a collection are let go
    /// here — each was one more owner, and the first edit after a caught error
    /// copied the whole of it (ZYVM-039). Nothing reads them again: what a name
    /// is bound to, and what the statements around still use, is left alone.
    fn let_go_of_failed(&mut self, begin: usize) {
        let kept: HashSet<Reg> = self.register_map.values().chain(&self.live_temps).copied().collect();
        let mut held = Vec::new();
        for r in self.instructions[begin..].iter().filter_map(takes_a_value) {
            if !kept.contains(&r) && !held.contains(&r) {
                held.push(r);
            }
        }
        for r in held {
            self.emit(Instruction::LoadUnit(r));
        }
    }

    /// Look up which register holds a variable.
    fn get_reg(&self, name: &str) -> Result<Reg, CompileError> {
        self.register_map
            .get(name)
            .copied()
            .filter(|_| !self.function_again(name))
            .ok_or_else(|| CompileError::UndefinedVariable(name.to_string()))
    }

    fn emit(&mut self, instr: Instruction) -> usize {
        match &instr {
            Instruction::Call(d, ..) | Instruction::CallDynamic(d, ..) | Instruction::CallBuiltin(d, ..)
            | Instruction::NewArray(d) | Instruction::MakeTuple(d, _) | Instruction::MakeNamedTuple(d, ..) => {
                self.collection_temps.insert(*d);
            }
            Instruction::AddInt(_, a, b) | Instruction::SubInt(_, a, b) | Instruction::MulInt(_, a, b)
            | Instruction::DivInt(_, a, b) | Instruction::ModInt(_, a, b) | Instruction::PowInt(_, a, b)
            | Instruction::AddFloat(_, a, b) | Instruction::SubFloat(_, a, b) | Instruction::MulFloat(_, a, b)
            | Instruction::DivFloat(_, a, b) | Instruction::PowFloat(_, a, b) => {
                self.collection_temps.remove(a);
                self.collection_temps.remove(b);
            }
            Instruction::NegInt(_, a) | Instruction::NegFloat(_, a)
            | Instruction::AddIntImm(_, a, _) | Instruction::SubIntImm(_, a, _) | Instruction::MulIntImm(_, a, _) => {
                self.collection_temps.remove(a);
            }
            _ => {}
        }
        let pos = self.instructions.len();
        self.instructions.push(instr);
        self.src.push(self.cur_src);
        pos
    }

    fn current_label(&self) -> Label {
        self.instructions.len() as Label
    }

    /// Emit a Jump placeholder; returns the instruction position for later patching.
    fn emit_jump_placeholder(&mut self) -> usize {
        self.emit(Instruction::Jump(0))
    }

    /// Emit a JumpIfNot placeholder; returns position for later patching.
    fn emit_jump_if_not_placeholder(&mut self, cond: Reg) -> usize {
        self.emit(Instruction::JumpIfNot(cond, 0))
    }

    /// The jump of a `?` / `_?` condition, which refuses what is not a Bool.
    fn emit_jump_cond_placeholder(&mut self, cond: Reg) -> usize {
        self.emit(Instruction::JumpIfNotCond(cond, 0))
    }

    fn patch_jump(&mut self, pos: usize, target: Label) {
        match &mut self.instructions[pos] {
            Instruction::Jump(lbl) => *lbl = target,
            Instruction::JumpIf(_, lbl) => *lbl = target,
            Instruction::JumpIfNot(_, lbl) => *lbl = target,
            Instruction::JumpIfNotCond(_, lbl) => *lbl = target,
            Instruction::MatchStr(_, _, lbl) => *lbl = target,
            Instruction::MatchInt(_, _, lbl) => *lbl = target,
            Instruction::MatchBool(_, _, lbl) => *lbl = target,
            _ => panic!("patch_jump called on non-jump instruction at {}", pos),
        }
    }

    /// What is in scope where a block begins, for `leave_scope`.
    fn save_scope(&self) -> ScopeMark {
        ScopeMark {
            names: self.register_map.keys().cloned().collect(),
            sure: self.sure.clone(),
            dead: self.dead.clone(),
        }
    }

    /// The block that began at `mark` has ended, or may not have run: the names
    /// born in it are gone, and nothing it did to a hot name is known.
    fn leave_scope(&mut self, mark: ScopeMark) {
        self.dead = mark.dead;
        for name in self.register_map.keys() {
            if !mark.names.contains(name) && !self.hot.contains_key(name) {
                self.dead.insert(name.clone());
            }
        }
        self.sure = mark.sure;
    }

    /// `leave_scope`, letting go of what the block's names held.
    fn zero_new_vars(&mut self, mark: ScopeMark) {
        let new_vars: Vec<(String, Reg)> = self.register_map
            .iter()
            .filter(|(name, _)| !mark.names.contains(name.as_str()) && !self.hot.contains_key(name.as_str()))
            .map(|(n, &r)| (n.clone(), r))
            .collect();
        for (name, reg) in new_vars {
            self.emit(Instruction::LoadUnit(reg));  // BUG-VMJS-004, as below
            self.register_map.remove(&name);
        }
        self.leave_scope(mark);
    }

    /// `name` is a variable here, whatever its register says.
    fn in_scope(&self, name: &str) -> bool {
        self.register_map.contains_key(name) && !self.dead.contains(name)
    }

    /// `name`, marked `°` and not in scope yet, will live `depth` loops deep.
    fn declare_hot(&mut self, name: &str, depth: usize) -> Result<Reg, CompileError> {
        self.alloc_reg(name)?;
        self.dead.remove(name);
        let born = self.fresh_reg()?;
        self.hot.insert(name.to_string(), HotVar { born, depth });
        Ok(born)
    }

    /// The register that says whether `name` has been born, when it has to be
    /// asked: `name` is hot and its first use may not have run.
    fn unborn(&self, name: &str) -> Option<Reg> {
        if self.sure.contains(name) {
            return None;
        }
        self.hot.get(name).map(|h| h.born)
    }

    /// `name` has just been given a value.
    fn wrote(&mut self, name: &str) {
        self.dead.remove(name);
        if self.hot.contains_key(name) {
            self.sure.insert(name.to_string());
        }
    }

    /// The loop just popped off `loop_stack` has ended, and with it its names.
    fn leave_loop(&mut self, mark: ScopeMark) {
        let depth = self.loop_stack.len() + 1;
        let mut ended: Vec<String> = self.hot.iter()
            .filter(|(_, h)| h.depth == depth)
            .map(|(name, _)| name.clone())
            .collect();
        ended.sort();
        for name in ended {
            self.hot.remove(&name);
            if let Some(reg) = self.register_map.remove(&name) {
                // Through `emit`, so `src` keeps one position per instruction: a
                // bare push shifted every later position by one (BUG-VMJS-004).
                self.emit(Instruction::LoadUnit(reg));
            }
        }
        self.leave_scope(mark);
    }

    /// Inside a `:>` — at any depth, including a `!?` written inside one.
    ///
    /// BUG-ZYB-011: a `:>` is cleanup and does not decide the return value, so
    /// a `<~` inside one evaluates its expression (for the side effects it may
    /// have) and ends the block. Without this the block, emitted inline,
    /// would return from the function and discard the value the try block was
    /// carrying — and it would do it differently in each engine.
    fn in_finally(&self) -> bool {
        self.try_stack.iter().any(|t| t.region == TryRegion::Finally)
    }

    fn patch_try_begin(&mut self, pos: usize, target: Label) {
        match &mut self.instructions[pos] {
            Instruction::TryBegin(lbl, _) => *lbl = target,
            _ => panic!("patch_try_begin called on non-TryBegin instruction at {}", pos),
        }
    }

    fn into_chunk(mut self, num_params: u16) -> Chunk {
        let old_num_registers = self.next_reg;
        self.emit(Instruction::Halt);
        let (instructions, src, num_registers) =
            eliminate_dead_code(self.instructions, self.src, old_num_registers, num_params);
        Chunk {
            name: self.name,
            instructions,
            num_registers,
            num_params,
            src,
        }
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// Module constant value (evaluated at compile time for module imports)
// ──────────────────────────────────────────────────────────────────────────────

/// Exported surface of a compiled module, recorded so later imports of the
/// same file register a new alias without recompiling (L23/MM-10).
#[derive(Clone, Default)]
struct CompiledModuleExports {
    /// public function name → chunk index (includes function re-exports)
    functions: Vec<(String, FuncIdx)>,
    /// public function name → builtin id (stdlib re-exports through this module)
    builtins: Vec<(String, u16)>,
    /// public constant name → value (includes constant re-exports)
    constants: Vec<(String, ModuleConst)>,
}

/// Whether an expression can only ever produce a Bool, judged from its shape
/// alone. Used to keep `@ n <= 3` on the plain WHILE path instead of paying for
/// the runtime type test that `@ <expr>` of unknown type needs.
fn expr_is_always_bool(expr: &Expr) -> bool {
    match expr.unwrap_group() {
        Expr::Literal(lit) => matches!(lit.value, Literal::Bool(_)),
        Expr::Binary(b) => matches!(
            b.op,
            BinaryOp::Eq | BinaryOp::Neq | BinaryOp::Lt | BinaryOp::Gt
                | BinaryOp::Le | BinaryOp::Ge
        ) || (matches!(b.op, BinaryOp::And | BinaryOp::Or)
            && expr_is_always_bool(&b.left)
            && expr_is_always_bool(&b.right)),
        Expr::Unary(u) => matches!(u.op, UnaryOp::Not),
        _ => false,
    }
}

/// Auto-free (v0.0.8): overwrite each scheduled variable's register with Unit
/// right after its last use, releasing the heap value it held. Names without
/// a register (never materialized on this path) are skipped.
/// Every name a `\` ends anywhere in these statements, nested blocks included.
/// Nested function and lambda bodies are not entered: they have their own ctx.
fn destroyed_names(stmts: &[Statement], out: &mut HashSet<String>) {
    for stmt in stmts {
        match stmt {
            Statement::LifetimeEnd(l) => { out.insert(l.variable_name.clone()); }
            Statement::If(i) => {
                destroyed_names(&i.then_block.statements, out);
                for b in &i.else_if_branches { destroyed_names(&b.block.statements, out); }
                if let Some(e) = &i.else_block { destroyed_names(&e.statements, out); }
            }
            Statement::Loop(l) => destroyed_names(&l.body.statements, out),
            Statement::Try(t) => {
                destroyed_names(&t.try_block.statements, out);
                for c in &t.catch_clauses { destroyed_names(&c.block.statements, out); }
                if let Some(f) = &t.finally_clause { destroyed_names(&f.block.statements, out); }
            }
            Statement::Match(m) => {
                for c in &m.cases {
                    if let Some(b) = &c.block { destroyed_names(&b.statements, out); }
                }
            }
            Statement::TuiBlock(t) => destroyed_names(&t.body.statements, out),
            _ => {}
        }
    }
}

fn emit_auto_free(ctx: &mut FunctionCtx, names: &[String]) {
    for name in names {
        if let Ok(reg) = ctx.get_reg(name) {
            ctx.emit(Instruction::LoadUnit(reg));
        }
    }
}

#[derive(Clone)]
enum ModuleConst {
    /// `##_` — the absence of a value, which is a literal like any other.
    Unit,
    Int(i64),
    Float(f64),
    String(String),
    Bool(bool),
    Char(char),
    /// `[1, 2, 3]` — recursive, so a nested collection is one constant.
    Array(Vec<ModuleConst>),
    /// `(1, 2)` — the positional tuple.
    Tuple(Vec<ModuleConst>),
    /// `(a: 1, b: 2)` — the dictionary, in declaration order.
    Dict(Vec<(String, ModuleConst)>),
}

impl ModuleConst {
    /// A collection is not inlined at its use sites the way a scalar is.
    ///
    /// A scalar constant costs one `Load*` wherever it is named. A collection
    /// costs one instruction per element, every time — so a table of sixty keys
    /// would be rebuilt on every lookup, and a module table is exactly the thing
    /// that gets looked up in a loop. Collections become globals instead,
    /// materialized once when the VM starts.
    fn is_collection(&self) -> bool {
        matches!(self, ModuleConst::Array(_) | ModuleConst::Tuple(_) | ModuleConst::Dict(_))
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// Top-level Compiler
// ──────────────────────────────────────────────────────────────────────────────

pub struct Compiler {
    string_pool: Vec<String>,
    functions: Vec<Chunk>,
    function_index: HashMap<String, FuncIdx>,
    /// Module constants: "alias.NAME" → value (for module member access)
    module_constants: HashMap<String, ModuleConst>,
    /// Global constants: NAME → value (for inlining module-level vars into function bodies)
    global_consts: HashMap<String, ModuleConst>,
    /// Output param map: FuncIdx → Vec<bool> (true = output param at that position)
    output_param_map: HashMap<FuncIdx, Vec<bool>>,
    /// When true, undefined variable references emit RaiseError instead of compile error.
    /// Set when compiling function bodies (matches tree-walker's runtime detection).
    in_function_body: bool,
    /// Base directory of the source file (for resolving relative paths in Execute)
    base_dir: Option<PathBuf>,
    /// Files currently being compiled (for circular import detection)
    loading_stack: HashSet<PathBuf>,
    /// Every file compiled into this program, indexed by `SrcPos::file`.
    /// Index 0 is the script; a module joins the list when it is first compiled.
    files: Vec<String>,
    /// Which of `files` the statements now being compiled belong to. Saved and
    /// restored around each module, so a module's bodies are stamped with the
    /// module even though the compiler is one object for the whole program.
    cur_file: u16,
    /// The directory of the file being compiled, when it is a module: a
    /// subscript `</ file />` inside it is resolved from there, not from the
    /// program's (GLB-017 I). `None` for the program itself.
    cur_dir: Option<PathBuf>,
    /// Local function scope active during module compilation (plain name → FuncIdx).
    /// Allows module functions to call private sibling functions.
    module_scope: HashMap<String, FuncIdx>,
    /// The names that are functions where the body being compiled is written.
    functions_in_view: std::rc::Rc<HashSet<String>>,
    /// Module-level mutable variables: name → global var index.
    /// Active during module function compilation so references emit LoadGlobal/StoreGlobal.
    global_var_map: HashMap<String, u16>,
    /// Initial values for global module variables (indexed by u16)
    global_var_inits: Vec<zymbol_bytecode::GlobalInit>,
    /// A SCRIPT's file-level variables: name → global var index.
    ///
    /// Separate from `global_var_map` because the semantics differ. Module state
    /// is SHARED — a module function writes it and the write persists, which is
    /// what module state is for. A script's file variables are CAPTURED: a
    /// function reads them and a write stays inside the call, exactly as a
    /// lambda behaves (ERROR-ZYB-002). So these emit `LoadGlobal` on a read and
    /// never `StoreGlobal` from inside a function body.
    file_var_map: HashMap<String, u16>,
    /// Known module aliases (registered via import). Used to distinguish
    /// "private function" errors from "completely unknown" errors at call sites.
    known_module_aliases: HashSet<String>,
    /// Auto-free (v0.0.8): program-wide exclusion set for the program (or
    /// module) currently being compiled — names never freed early. Saved and
    /// restored around module compilation.
    auto_free_excluded: HashSet<String>,
    /// L23/MM-10: modules already compiled, keyed by canonical file path.
    /// Re-importing the same file — under another alias or from another
    /// importer — binds to the same chunks and global-variable slots, so
    /// module state is shared per file path (tree-walker parity).
    compiled_modules: HashMap<PathBuf, CompiledModuleExports>,
    /// Builtin function IDs: "alias::func" → builtin_id (for std/math, std/random).
    builtin_map: HashMap<String, u16>,
    /// Declared parameter count per compiled function, so a call with the wrong
    /// number of arguments fails the way the tree-walker fails it. `Instruction::Call`
    /// ignores `arg_regs.len()` entirely: it copies every argument into the callee's
    /// registers, so one argument too many overwrote a local of the callee and the
    /// program carried on with corrupted state, while the tree-walker raised.
    func_arity: HashMap<FuncIdx, u16>,
    /// Declared argument count per builtin id; `-1` for the variadic ones.
    /// Same purpose as `func_arity`, for `CallBuiltin`.
    builtin_arity: HashMap<u16, i32>,
}

impl Compiler {
    pub fn compile(program: &zymbol_ast::Program) -> Result<CompiledProgram, CompileError> {
        Self::compile_with_dir(program, None)
    }

    pub fn compile_with_dir(program: &zymbol_ast::Program, base_dir: Option<&Path>) -> Result<CompiledProgram, CompileError> {
        Self::compile_named(program, base_dir, None)
    }

    /// Compile, recording `main_name` as the file the top-level statements came
    /// from. A runtime error reports the file it happened in, and the script's
    /// own name is the one thing the AST does not carry — so whoever read the
    /// file hands it over. Without it the script's frames report a line and no
    /// file, which is what `None` means downstream.
    pub fn compile_named(
        program: &zymbol_ast::Program,
        base_dir: Option<&Path>,
        main_name: Option<&str>,
    ) -> Result<CompiledProgram, CompileError> {
        let mut compiler = Compiler {
            string_pool: Vec::new(),
            functions: Vec::new(),
            function_index: HashMap::new(),
            module_constants: HashMap::new(),
            global_consts: HashMap::new(),
            output_param_map: HashMap::new(),
            in_function_body: false,
            base_dir: base_dir.map(|p| p.to_path_buf()),
            loading_stack: HashSet::new(),
            files: vec![main_name.unwrap_or("").to_string()],
            cur_file: 0,
            cur_dir: None,
            module_scope: HashMap::new(),
            functions_in_view: Default::default(),
            global_var_map: HashMap::new(),
            global_var_inits: Vec::new(),
            file_var_map: HashMap::new(),
            known_module_aliases: HashSet::new(),
            compiled_modules: HashMap::new(),
            builtin_map: HashMap::new(),
            func_arity: HashMap::new(),
            builtin_arity: HashMap::new(),
            auto_free_excluded: HashSet::new(),
        };

        // Auto-free (v0.0.8): same last-use analysis as the tree-walker.
        // Computed before imports — compile_import swaps in each module's own
        // exclusion set while compiling module function bodies.
        compiler.auto_free_excluded = zymbol_semantic::auto_free_exclusions(program);

        // Process imports first — register module functions as "alias::func"
        if let Some(base) = base_dir {
            for import in &program.imports {
                compiler.compile_import(import, base)?;
            }
        }

        compiler.functions_in_view = std::rc::Rc::new(program.statements.iter().filter_map(|s| match s {
            Statement::FunctionDecl(d) => Some(d.name.clone()),
            _ => None,
        }).collect());
        // First pass: register function names so forward calls work (Fase 4B)
        // Also register output param info so compile_call can set up writeback.
        for stmt in &program.statements {
            if let Statement::FunctionDecl(decl) = stmt {
                let idx = compiler.functions.len() as FuncIdx;
                compiler.function_index.insert(decl.name.clone(), idx);
                compiler.func_arity.insert(idx, decl.parameters.len() as u16);
                // Register output param flags
                let out_flags: Vec<bool> = decl.parameters.iter()
                    .map(|p| p.kind == zymbol_ast::ParameterKind::Output)
                    .collect();
                if out_flags.iter().any(|&b| b) {
                    compiler.output_param_map.insert(idx, out_flags);
                }
                // placeholder — will be replaced in second pass
                compiler.functions.push(Chunk::new(&decl.name));
            }
        }

        // Collect global IMMUTABLE constants (:=) so function bodies can inline them.
        // Mutable assignments (=) are NOT inlined to preserve function scope isolation.
        // A collection constant becomes a global instead of being inlined — see
        // `ModuleConst::is_collection`.
        for stmt in &program.statements {
            if let Statement::ConstDecl(c) = stmt {
                if let Some(mc) = Self::eval_const_expr(&c.value) {
                    if mc.is_collection() {
                        if !compiler.global_var_map.contains_key(&c.name) {
                            let gvar_idx = compiler.global_var_inits.len() as u16;
                            compiler.global_var_inits.push(Self::global_init_of(&mc));
                            compiler.global_var_map.insert(c.name.clone(), gvar_idx);
                        }
                    } else {
                        compiler.global_consts.insert(c.name.clone(), mc);
                    }
                }
            }
        }

        // Register the SCRIPT's file-level variables as globals, so a function
        // body can read them (ERROR-ZYB-002). Reading is all they are for: the
        // write-back happens only from `<main>`, so a write inside a function
        // stays in that call.
        //
        // Registered BEFORE the function bodies are compiled, because that is
        // when the reads are emitted. Only in a script — a module's own state
        // already goes through `global_var_map`, and it is shared rather than
        // captured.
        //
        // And only the names a function body MENTIONS. A function reads a file
        // variable in one way that the analyser allows — calling a lambda that
        // lives in one — so nearly no variable needs a slot, and one that has
        // it pays for it: the slot is a second owner of the value, written on
        // every assignment. That made an edit in place copy the collection
        // (ZYVM-013), and it would make an output parameter copy the one it was
        // lent (GLB-117).
        if program.module_decl.is_none() {
            let mut reachable: HashSet<String> = HashSet::new();
            for stmt in &program.statements {
                if let Statement::FunctionDecl(decl) = stmt {
                    // A parameter shadows the file variable of the same name
                    // in the whole body: `take(bufs<~)` mentions its own
                    // `bufs`, never the file's, and giving the file's a slot
                    // for it made every call copy the collection it lent
                    // (BUG-ZYE-011).
                    let own: HashSet<&str> = decl.parameters.iter().map(|p| p.name.as_str()).collect();
                    reachable.extend(
                        zymbol_semantic::mentioned_names(&decl.body)
                            .into_iter()
                            .filter(|n| !own.contains(n.as_str())),
                    );
                }
            }
            for stmt in &program.statements {
                // A constant that is computed — `K := 5 + 5` — is not a value a
                // function can hold a copy of, and is read where it is, like a
                // variable: a constant is global (MEM-1, GLB-195).
                let name = match stmt {
                    Statement::Assignment(a) => &a.name,
                    Statement::ConstDecl(c) if !compiler.global_consts.contains_key(&c.name) => &c.name,
                    _ => continue,
                };
                {
                    if !reachable.contains(name)
                        || compiler.global_var_map.contains_key(name)
                        || compiler.file_var_map.contains_key(name)
                    {
                        continue;
                    }
                    let idx = compiler.global_var_inits.len() as u16;
                    compiler
                        .global_var_inits
                        .push(zymbol_bytecode::GlobalInit::Unit);
                    compiler.file_var_map.insert(name.clone(), idx);
                }
            }
        }

        // Compile function bodies
        let func_decls: Vec<&FunctionDecl> = program
            .statements
            .iter()
            .filter_map(|s| {
                if let Statement::FunctionDecl(d) = s {
                    Some(d)
                } else {
                    None
                }
            })
            .collect();

        for decl in func_decls {
            let chunk = compiler.compile_function(decl)?;
            let idx = compiler.function_index[&decl.name] as usize;
            compiler.functions[idx] = chunk;
        }

        // Compile main body, freeing registers after each variable's last use
        // (auto-free, v0.0.8 — mirrors the tree-walker's top-level schedule).
        let main_schedule = zymbol_semantic::region_schedule(
            &program.statements,
            &[],
            &compiler.auto_free_excluded,
        );
        let mut ctx = compiler.new_ctx("<main>");
        destroyed_names(&program.statements, &mut ctx.destroyable);
        for (i, stmt) in program.statements.iter().enumerate() {
            if !matches!(stmt, Statement::FunctionDecl(_)) {
                compiler.compile_stmt(stmt, &mut ctx)?;
            }
            if let Some(names) = main_schedule.get(&i) {
                emit_auto_free(&mut ctx, names);
            }
        }
        let main_chunk = ctx.into_chunk(0);

        let mut compiled = CompiledProgram::new(main_chunk);
        compiled.functions = compiler.functions;
        compiled.string_pool = compiler.string_pool;
        compiled.global_var_inits = compiler.global_var_inits;
        compiled.files = compiler.files;
        Ok(compiled)
    }

    /// Process a module import: load, parse, and compile exported + private functions,
    /// registering exported ones as `alias::func_name` in function_index.
    /// Also handles: circular import detection, nested sub-imports, and re-exports.
    fn compile_import(&mut self, import: &zymbol_ast::ImportStmt, base_dir: &Path) -> Result<(), CompileError> {
        // Detect stdlib modules (std/math, std/random, std/json, std/io, std/net, std/term) — no file needed.
        // `is_stdlib()` requires a bare path (no ./, ../, /, or ~/ prefix) whose first component
        // is literally "std" — matching the tree-walker's and semantic analyzer's check. The old
        // `parent_levels == 0` test was weaker: it also matched `./std/math` (parent_levels is 0
        // for `./` too), which would wrongly treat a same-directory `std/` folder as the stdlib.
        if import.path.is_stdlib() {
            let module_key = import.path.components.join("/");
            if let Some(entries) = stdlib_builtin_entries(&module_key) {
                let alias = import.alias.clone();
                let declared = zymbol_common::stdlib::module(&module_key);
                for (func_name, builtin_id) in entries {
                    self.builtin_map.insert(format!("{}::{}", alias, func_name), builtin_id);
                    // Keyed by builtin id, not by "alias::func", so an i18n layer
                    // that re-exports the builtin under another name keeps its arity.
                    if let Some(f) = declared.and_then(|m| m.function(func_name)) {
                        self.builtin_arity.insert(builtin_id, f.arity);
                    }
                }
                if module_key == "std/math" {
                    self.module_constants.insert(
                        format!("{}.PI", alias),
                        ModuleConst::Float(std::f64::consts::PI),
                    );
                    self.module_constants.insert(
                        format!("{}.E", alias),
                        ModuleConst::Float(std::f64::consts::E),
                    );
                }
                self.known_module_aliases.insert(alias);
                return Ok(());
            }

            // A stdlib path that has no entries here (`std/db` or `std/net` in a
            // build without the `db` or `http` feature, or a typo like `std/mth`)
            // has no file to fall back to: `resolve_from` returns None for stdlib
            // paths by contract. Report it now, exactly as the tree-walker does in
            // load_stdlib_module — the fallthrough below reported `std/db.zy`, and
            // the two engines then disagreed on every `<# std/db` in a binary
            // without `db`, which is what ships in the Linux packages.
            return Err(CompileError::ModuleNotFound(module_key));
        }

        // Resolve via the single source of truth in zymbol-ast, which handles ./, ../, /abs
        // and ~/home uniformly. This used to be reimplemented here and ignored
        // is_absolute/home_relative entirely (always resolving against base_dir), so
        // `<# /opt/lib/x => x` compiled to a different file under the VM than under the
        // tree-walker. See ModulePath::resolve_from for the shared rule.
        let path = import.path.resolve_from(base_dir).ok_or_else(|| {
            CompileError::ModuleNotFound(format!("{}.zy", import.path.components.join("/")))
        })?;

        // Canonicalize for reliable circular import detection
        let canonical = path.canonicalize().unwrap_or_else(|_| path.clone());

        // L23/MM-10: the same module file compiles once — a later import (any
        // alias, any importer) just binds the alias to the cached exports, so
        // every alias shares the same chunks and global-variable slots.
        if let Some(exports) = self.compiled_modules.get(&canonical).cloned() {
            self.register_module_alias(&import.alias, &exports);
            return Ok(());
        }

        // Circular import detection — use module stem name to match WT message format
        if self.loading_stack.contains(&canonical) {
            let module_name = path.file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("unknown")
                .to_string();
            return Err(CompileError::CircularImport(module_name));
        }
        self.loading_stack.insert(canonical.clone());

        // Read module source
        let source = std::fs::read_to_string(&path)
            .map_err(|_| CompileError::ModuleNotFound(path.display().to_string()))?;

        // Lex + parse
        let file_id = zymbol_span::FileId(0);
        let lexer = zymbol_lexer::Lexer::new(&source, file_id);
        let (tokens, lex_errs) = lexer.tokenize();
        // The lexer's own errors, reported as the lexer's — this engine threw
        // them away and let the parser trip over the broken tokens, so a module
        // with an unterminated string was announced as `1 parse error(s)` where
        // the tree-walker and zyjs both say `1 lexer error(s)`. Two stages, two
        // sentences, as `load_module` has always had them.
        if !lex_errs.is_empty() {
            let shown_path = path.display().to_string();
            let detail: Vec<String> = lex_errs.iter().map(|d| {
                let loc = d.span
                    .map(|s| format!("{}:{}:{}", shown_path, s.start.line, s.start.column))
                    .unwrap_or_else(|| shown_path.clone());
                let mut msg = format!("  {}: {}", loc, d.message);
                if let Some(help) = &d.help {
                    msg.push_str(&format!("\n    help: {}", help));
                }
                msg
            }).collect();
            return Err(CompileError::ModuleParse(format!(
                "{} lexer error(s) in '{}'\n{}",
                lex_errs.len(),
                shown_path,
                detail.join("\n")
            )));
        }
        let parser = zymbol_parser::Parser::new(tokens);
        let module_prog = parser.parse().map_err(|errors| {
            // The path as written, not `canonical` — same rule as the semantic gate
            // below, and for the same reason. `canonicalize()` is for identity
            // (cycle detection), never for text a user reads: on Windows it returns
            // the extended-length form, so this message named the module
            // `\\?\D:\...\sistema.zy` while the tree-walker named `D:\...\sistema.zy`.
            // A path the user cannot type, and a tree-walker/VM mismatch that only
            // appears off Linux, where canonicalize changes nothing visible.
            let shown_path = path.display().to_string();
            let detail: Vec<String> = errors.iter().map(|d| {
                let loc = d.span
                    .map(|s| format!("{}:{}:{}", shown_path, s.start.line, s.start.column))
                    .unwrap_or_else(|| shown_path.clone());
                let mut msg = format!("  {}: {}", loc, d.message);
                if let Some(help) = &d.help {
                    msg.push_str(&format!("\n    help: {}", help));
                }
                msg
            }).collect();
            CompileError::ModuleParse(format!(
                "{} parse error(s) in '{}'\n{}",
                errors.len(),
                shown_path,
                detail.join("\n")
            ))
        })?;

        // MM-4: same semantic gate as the tree-walker's load_module — a module
        // that reassigns constants or violates scope rules must not compile.
        // The message uses the non-canonical path to match the tree-walker's
        // error text (engine parity).
        {
            let mut analyzer = zymbol_semantic::VariableAnalyzer::new();
            let _warnings = analyzer.analyze(&module_prog);
            let mut semantic_errors: Vec<zymbol_error::Diagnostic> =
                analyzer.semantic_errors().to_vec();
            let mut type_checker = zymbol_semantic::TypeChecker::new();
            semantic_errors.extend(type_checker.check_errors(&module_prog));
            if !semantic_errors.is_empty() {
                let disp_path = path.display().to_string();
                let detail: Vec<String> = semantic_errors.iter().map(|d| {
                    let loc = d.span
                        .map(|s| format!("{}:{}:{}", disp_path, s.start.line, s.start.column))
                        .unwrap_or_else(|| disp_path.clone());
                    let mut msg = format!("  {}: {}", loc, d.message);
                    if let Some(help) = &d.help {
                        msg.push_str(&format!("\n    help: {}", help));
                    }
                    msg
                }).collect();
                return Err(CompileError::ModuleParse(format!(
                    "{} semantic error(s) in '{}'\n{}",
                    semantic_errors.len(),
                    disp_path,
                    detail.join("\n")
                )));
            }
        }

        let module_base_dir = path.parent().unwrap_or(Path::new(".")).to_path_buf();

        // From here to the end of this module, instructions belong to the
        // module's file. Saved and restored rather than set once: a module that
        // imports another must go back to being itself when that one is done.
        let saved_file = self.cur_file;
        let saved_dir = self.cur_dir.replace(module_base_dir.clone());
        let module_file_idx = {
            let name = zymbol_span::display_path(&path);
            match self.files.iter().position(|f| *f == name) {
                Some(i) => i as u16,
                None => {
                    self.files.push(name);
                    (self.files.len() - 1) as u16
                }
            }
        };
        self.cur_file = module_file_idx;

        // Recursively process sub-imports of the module (for nested imports like i18n modules)
        for sub_import in &module_prog.imports {
            self.compile_import(sub_import, &module_base_dir)?;
        }
        self.cur_file = module_file_idx;

        let alias = import.alias.clone();

        // Collect ALL function names (exported + private) for module_scope
        let all_func_names: Vec<String> = module_prog.statements.iter().filter_map(|s| {
            if let Statement::FunctionDecl(d) = s { Some(d.name.clone()) } else { None }
        }).collect();

        // Collect exported items (Own = local, ReExport = from sub-module)
        let mut own_func_exports: Vec<(String, String)> = Vec::new(); // (internal, public)
        let mut own_const_exports: Vec<(String, String)> = Vec::new();
        let mut reexport_funcs: Vec<(String, String, String)> = Vec::new(); // (src_alias, item_name, public_name)
        let mut reexport_consts: Vec<(String, String, String)> = Vec::new();

        if let Some(decl) = &module_prog.module_decl {
            if let Some(export_block) = &decl.export_block {
                for item in &export_block.items {
                    match item {
                        zymbol_ast::ExportItem::Own { name, rename, .. } => {
                            let public = rename.as_ref().unwrap_or(name).clone();
                            let is_func = module_prog.statements.iter().any(|s| {
                                matches!(s, Statement::FunctionDecl(d) if &d.name == name)
                            });
                            if is_func {
                                own_func_exports.push((name.clone(), public));
                            } else {
                                own_const_exports.push((name.clone(), public));
                            }
                        }
                        zymbol_ast::ExportItem::ReExport { module_alias, item_name, item_type, rename, .. } => {
                            let public = rename.as_ref().unwrap_or(item_name).clone();
                            match item_type {
                                zymbol_ast::ItemType::Function =>
                                    reexport_funcs.push((module_alias.clone(), item_name.clone(), public)),
                                zymbol_ast::ItemType::Constant =>
                                    reexport_consts.push((module_alias.clone(), item_name.clone(), public)),
                            }
                        }
                    }
                }
            }
        }

        // Reserve slots for ALL module functions (exported + private)
        let start_idx = self.functions.len();
        let mut local_scope: HashMap<String, FuncIdx> = HashMap::new();
        for (i, name) in all_func_names.iter().enumerate() {
            let idx = (start_idx + i) as FuncIdx;
            local_scope.insert(name.clone(), idx);
            self.functions.push(Chunk::new(name.as_str()));
        }

        // Register output-param flags for module functions, exactly as the main
        // program's first pass does for its own. Without this, a call to
        // `alias::f(x<~)` compiled with no SetupOutputWriteback and the caller's
        // variable was silently never updated — no error, no warning, just the
        // original value, diverging from the tree-walker (HLZ-008).
        for stmt in &module_prog.statements {
            if let Statement::FunctionDecl(decl) = stmt {
                if let Some(&idx) = local_scope.get(&decl.name) {
                    self.func_arity.insert(idx, decl.parameters.len() as u16);
                    let out_flags: Vec<bool> = decl
                        .parameters
                        .iter()
                        .map(|p| p.kind == zymbol_ast::ParameterKind::Output)
                        .collect();
                    if out_flags.iter().any(|&b| b) {
                        self.output_param_map.insert(idx, out_flags);
                    }
                }
            }
        }

        // Mark this module alias as known (for private-function error detection)
        self.known_module_aliases.insert(alias.to_string());

        // Collect exported functions as (public_name → chunk idx).
        // Alias-qualified registration happens once at the end via
        // register_module_alias, shared with the compiled_modules cache path.
        let mut exports = CompiledModuleExports::default();
        for (internal, public) in &own_func_exports {
            if let Some(&idx) = local_scope.get(internal) {
                exports.functions.push((public.clone(), idx));
            }
        }

        // Collect module-level immutable constants (:=) for function body inlining.
        // A collection constant becomes a global instead — see
        // `ModuleConst::is_collection`.
        let saved_global_consts = std::mem::take(&mut self.global_consts);

        // A module's own bindings SHADOW whatever the map already holds under
        // the same name, and the previous binding is put back when the module
        // is done. Skipping the insert instead would let a module read the
        // program's `TABLA` under its own name — which became reachable the
        // moment program-level collection constants started living here too.
        let mut shadowed_gvars: Vec<(String, Option<u16>)> = Vec::new();
        let bind_gvar = |compiler: &mut Self,
                             name: &str,
                             init: zymbol_bytecode::GlobalInit,
                             shadowed: &mut Vec<(String, Option<u16>)>| {
            let gvar_idx = compiler.global_var_inits.len() as u16;
            compiler.global_var_inits.push(init);
            let prev = compiler.global_var_map.insert(name.to_string(), gvar_idx);
            shadowed.push((name.to_string(), prev));
        };

        for stmt in &module_prog.statements {
            if let Statement::ConstDecl(c) = stmt {
                if let Some(mc) = Self::eval_const_expr(&c.value) {
                    if mc.is_collection() {
                        bind_gvar(self, &c.name, Self::global_init_of(&mc), &mut shadowed_gvars);
                    } else {
                        self.global_consts.insert(c.name.clone(), mc);
                    }
                }
            }
        }

        // Register module-level mutable variables (= not :=) as global vars
        // so function bodies can read/write them across calls via LoadGlobal/StoreGlobal.
        for stmt in &module_prog.statements {
            if let Statement::Assignment(a) = stmt {
                if !shadowed_gvars.iter().any(|(n, _)| n == &a.name) {
                    let init = Self::eval_const_expr(&a.value)
                        .map(|mc| Self::global_init_of(&mc))
                        .unwrap_or(zymbol_bytecode::GlobalInit::Unit);
                    bind_gvar(self, &a.name, init, &mut shadowed_gvars);
                }
            }
        }

        // Activate module_scope so compile_call finds private sibling functions
        let saved_module_scope = std::mem::replace(&mut self.module_scope, local_scope);
        let saved_in_view = std::mem::replace(&mut self.functions_in_view,
            std::rc::Rc::new(self.module_scope.keys().cloned().collect()));

        // Auto-free (v0.0.8): module function bodies use the module's own
        // exclusion set (its module-level bindings are never freed early).
        let saved_auto_free_excluded = std::mem::replace(
            &mut self.auto_free_excluded,
            zymbol_semantic::auto_free_exclusions(&module_prog),
        );

        // Compile ALL function bodies (exported + private)
        for (i, name) in all_func_names.iter().enumerate() {
            let func_decl = module_prog.statements.iter().find_map(|s| {
                if let Statement::FunctionDecl(d) = s {
                    if &d.name == name { Some(d) } else { None }
                } else {
                    None
                }
            });
            if let Some(decl) = func_decl {
                let chunk = self.compile_function(decl)?;
                self.functions[start_idx + i] = chunk;
            }
        }

        // Restore module_scope, global_consts, and remove this module's global var entries
        self.module_scope = saved_module_scope;
        self.functions_in_view = saved_in_view;
        self.auto_free_excluded = saved_auto_free_excluded;
        self.global_consts = saved_global_consts;
        for (name, prev) in shadowed_gvars.iter().rev() {
            match prev {
                Some(idx) => { self.global_var_map.insert(name.clone(), *idx); }
                None => { self.global_var_map.remove(name); }
            }
        }

        // Collect own constant/variable exports
        for (internal_name, public_name) in &own_const_exports {
            // MEM-4 (GLB-009): only a CONSTANT may be exported. A module's
            // variables are its state, read and written by its own functions,
            // and the fence that keeps that from being a global variable is
            // that the state cannot leave. Accepting `Statement::Assignment`
            // here let `#> { n }` with `n = 0` export the variable's initial
            // value as if it were a constant — `E.n` printed 0 under the VM
            // while `zymbol check` said E005 and the tree-walker refused it.
            //
            // The static analyser is the one that names the defect where it is,
            // in the module's own export block; this is the run-time half
            // agreeing with it.
            let val_expr = module_prog.statements.iter().find_map(|s| {
                match s {
                    Statement::ConstDecl(c) if &c.name == internal_name => Some(&c.value),
                    _ => None,
                }
            });
            if let Some(expr) = val_expr {
                if let Some(mc) = Self::eval_const_expr(expr) {
                    exports.constants.push((public_name.clone(), mc));
                }
            }
        }

        // Handle re-exports from sub-modules (e.g., mat::sumar <= προσθέτω)
        for (src_alias, item_name, public_name) in &reexport_funcs {
            let src_qualified = format!("{}::{}", src_alias, item_name);
            if let Some(&idx) = self.function_index.get(&src_qualified) {
                exports.functions.push((public_name.clone(), idx));
            }
            // Propagate stdlib builtin re-exports (e.g., i18n adapter modules)
            if let Some(&bid) = self.builtin_map.get(&src_qualified) {
                exports.builtins.push((public_name.clone(), bid));
            }
        }
        for (src_alias, item_name, public_name) in &reexport_consts {
            let src_key = format!("{}.{}", src_alias, item_name);
            if let Some(mc) = self.module_constants.get(&src_key).cloned() {
                exports.constants.push((public_name.clone(), mc));
            }
        }

        // Register this alias and cache the exports so later imports of the
        // same file share chunks and global slots (L23/MM-10).
        self.register_module_alias(&alias, &exports);
        self.compiled_modules.insert(canonical.clone(), exports);

        // Done with this module — remove from loading stack, and go back to
        // being whichever file asked for it.
        self.loading_stack.remove(&canonical);
        self.cur_file = saved_file;
        self.cur_dir = saved_dir;

        Ok(())
    }

    /// Bind an import alias to a compiled module's exported surface:
    /// `alias::fn` → chunk idx / builtin id, `alias.CONST` → value.
    fn register_module_alias(&mut self, alias: &str, exports: &CompiledModuleExports) {
        for (public, idx) in &exports.functions {
            self.function_index.insert(format!("{}::{}", alias, public), *idx);
        }
        for (public, bid) in &exports.builtins {
            self.builtin_map.insert(format!("{}::{}", alias, public), *bid);
        }
        for (public, mc) in &exports.constants {
            self.module_constants.insert(format!("{}.{}", alias, public), mc.clone());
        }
        self.known_module_aliases.insert(alias.to_string());
    }

    fn new_ctx(&self, name: &str) -> FunctionCtx {
        FunctionCtx { functions_in_view: self.functions_in_view.clone(), ..FunctionCtx::new(name) }
    }

    fn compile_function(&mut self, decl: &FunctionDecl) -> Result<Chunk, CompileError> {
        let mut ctx = self.new_ctx(&decl.name);
        destroyed_names(&decl.body.statements, &mut ctx.destroyable);
        // Bind parameters to the first N registers
        for param in &decl.parameters {
            ctx.alloc_reg(&param.name)?;
            ctx.params.insert(param.name.clone());
        }
        let num_params = decl.parameters.len() as u16;

        // Auto-free (v0.0.8): free body locals and by-value params after their
        // last use. Output/Mutable params feed the caller write-back — never
        // freed early. Same analysis as the tree-walker (invisible).
        let mut excluded = self.auto_free_excluded.clone();
        let mut param_candidates: Vec<String> = Vec::new();
        for p in &decl.parameters {
            match p.kind {
                zymbol_ast::ParameterKind::Normal => param_candidates.push(p.name.clone()),
                _ => {
                    excluded.insert(p.name.clone());
                }
            }
        }
        let schedule =
            zymbol_semantic::region_schedule(&decl.body.statements, &param_candidates, &excluded);

        let prev_in_fn = self.in_function_body;
        self.in_function_body = true;
        let result = (|| -> Result<(), CompileError> {
            for (i, stmt) in decl.body.statements.iter().enumerate() {
                self.compile_stmt(stmt, &mut ctx)?;
                if let Some(names) = schedule.get(&i) {
                    emit_auto_free(&mut ctx, names);
                }
            }
            Ok(())
        })();
        self.in_function_body = prev_in_fn;
        result?;
        // Implicit return Unit if no explicit <~
        let unit_reg = ctx.alloc_temp()?;
        ctx.emit(Instruction::LoadUnit(unit_reg));
        ctx.emit(Instruction::Return(unit_reg));
        let chunk = ctx.into_chunk(num_params);
        Ok(chunk)
    }

    // ── Statement compilation ───────────────────────────────────────────────

    fn compile_stmt(
        &mut self,
        stmt: &Statement,
        ctx: &mut FunctionCtx,
    ) -> Result<(), CompileError> {
        // Which variables this statement writes through `<~`: their reads are
        // pinned while it is compiled (see `FunctionCtx::pinned`). A nested
        // statement has its own set — statements run one after another, so
        // what a sibling writes cannot reach back into this one's operands.
        let written = zymbol_semantic::names_written_through_output(stmt);
        let saved = std::mem::replace(&mut ctx.pinned, written);
        let saved_temps = std::mem::take(&mut ctx.state_temps);
        let saved_elems = std::mem::take(&mut ctx.elem_temps);
        let mark = ctx.live_temps.len();
        let out = self.compile_stmt_inner(stmt, ctx);
        // After a `<~` nothing runs, and what `?`, `??` and `@` read of their
        // own was a condition, or is held on purpose while they run.
        if !matches!(stmt, Statement::Return(_) | Statement::If(_) | Statement::Loop(_) | Statement::Match(_)) {
            Self::let_go_of_operands((0, 0), Reg::MAX, ctx);
        }
        ctx.pinned = saved;
        ctx.state_temps = saved_temps;
        ctx.elem_temps = saved_elems;
        ctx.release_temps(mark);
        out
    }

    fn compile_stmt_inner(
        &mut self,
        stmt: &Statement,
        ctx: &mut FunctionCtx,
    ) -> Result<(), CompileError> {
        // Everything emitted from here on belongs to this statement, until the
        // next one says otherwise. Nested statements overwrite it and do not
        // restore it, which is right: the instructions that follow an inner
        // block really do belong to whatever ran last.
        let sp = stmt.span();
        ctx.cur_src = SrcPos { file: self.cur_file, line: sp.start.line, column: sp.start.column };
        match stmt {
            Statement::Assignment(a) => {
                // `°`, on either side: the name gets the neutral of its
                // operation the first time this runs.
                if let Some(anchor) = a.anchor {
                    self.compile_first_use(a, anchor, ctx)?;
                }
                self.compile_assignment(&a.name, &a.value, a.sugar, ctx)
            }
            Statement::ConstDecl(c) => {
                self.compile_assignment(&c.name, &c.value, AssignSugar::None, ctx)
            }
            Statement::Output(o) => self.compile_output(o, ctx),
            Statement::Newline(_n) => {
                ctx.emit(Instruction::PrintNewline);
                Ok(())
            }
            Statement::If(if_stmt) => self.compile_if(if_stmt, ctx),
            Statement::Loop(lp) => self.compile_loop(lp, ctx),
            Statement::Break(b) => self.compile_break(b, ctx),
            Statement::Continue(c) => self.compile_continue(c, ctx),
            Statement::Return(r) => {
                // BUG-ZYB-011: inside a `:>`, `<~` is not a return. The value
                // is still computed — it may call something with an effect —
                // and then dropped.
                if ctx.in_finally() {
                    if let Some(val) = &r.value {
                        self.compile_expr(val, ctx)?;
                    }
                    return self.leave_finally(ctx);
                }
                // TCO: if `<~ f(args)` where f is the current function → TailCall.
                // Suppressed inside any `!?`: the call must not replace a frame
                // whose handler is armed — the callee's errors belong to it —
                // or that still owes a `:>`.
                if ctx.try_stack.is_empty() {
                    if let Some(val) = &r.value {
                        if let Expr::FunctionCall(call) = val.unwrap_group() {
                            if let Expr::Identifier(id) = call.callable.unwrap_group() {
                                if id.name == ctx.name {
                                    // Resolved as `compile_call` resolves it: a
                                    // module's own function is in `module_scope`,
                                    // and looking only in `function_index` made a
                                    // tail call in a module never one — the
                                    // tree-walker's was (ZYVM-027).
                                    if let Some(func_idx) = self.called_by_name(&id.name, ctx) {
                                        let mut arg_regs = Vec::with_capacity(call.arguments.len());
                                        for arg in &call.arguments {
                                            arg_regs.push(self.compile_expr(arg, ctx)?);
                                        }
                                        ctx.emit(Instruction::TailCall(func_idx, arg_regs));
                                        return Ok(());
                                    }
                                }
                            }
                        }
                    }
                }
                let reg = if let Some(val) = &r.value {
                    self.compile_expr(val, ctx)?
                } else {
                    let t = ctx.alloc_temp()?;
                    ctx.emit(Instruction::LoadUnit(t));
                    t
                };
                // The returned value is fixed BEFORE the finally runs, so a
                // finally that assigns to the same name cannot change what
                // comes back — which is what the other two engines do.
                //
                // The copy is the whole point: `compile_expr` on an identifier
                // hands back the variable's OWN register, not a temporary, so
                // `<~ v` followed by `v = "otro"` in the finally returned
                // "otro". Only paid when there is a finally to run.
                let reg = if ctx.try_stack.is_empty() {
                    reg
                } else {
                    let held = ctx.alloc_temp()?;
                    ctx.emit(Instruction::CopyReg(held, reg));
                    self.emit_try_exits(ctx, 0)?;
                    held
                };
                ctx.emit(Instruction::Return(reg));
                Ok(())
            }
            Statement::FunctionDecl(_) => {
                // Already handled in first pass
                Ok(())
            }
            Statement::Expr(expr_stmt) => {
                // Evaluate for side effects, discard result
                self.compile_expr(&expr_stmt.expr, ctx)?;
                Ok(())
            }
            // 4C: Match statement (discards result)
            Statement::Match(m) => {
                self.compile_match_stmt(m, ctx)
            }
            Statement::DestructureAssign(d) => self.compile_destructure_assign(d, ctx),
            Statement::Input(input) => {
                let dst = if let Ok(r) = ctx.get_reg(&input.variable) {
                    r
                } else {
                    ctx.alloc_reg(&input.variable)?
                };

                let prompt_reg = match &input.prompt {
                    None => None,
                    Some(InputPrompt::Simple(s)) => {
                        let idx = self.intern_string(s);
                        let r = ctx.alloc_temp()?;
                        ctx.emit(Instruction::LoadStr(r, idx));
                        Some(r)
                    }
                    Some(InputPrompt::Interpolated(parts)) => {
                        let mut build_parts: Vec<BuildPart> = Vec::new();
                        for part in parts {
                            match part {
                                StringPart::Text(s) => {
                                    let idx = self.intern_string(s);
                                    build_parts.push(BuildPart::Lit(idx));
                                }
                                StringPart::Variable(name) => {
                                    if let Ok(r) = ctx.get_reg(name) {
                                        self.check_born(name, ctx);
                                        build_parts.push(BuildPart::Reg(r));
                                    } else {
                                        let text = format!("{{{}}}", name);
                                        let idx = self.intern_string(&text);
                                        build_parts.push(BuildPart::Lit(idx));
                                    }
                                }
                            }
                        }
                        let r = ctx.alloc_temp()?;
                        ctx.emit(Instruction::BuildStr(r, build_parts));
                        Some(r)
                    }
                };

                let kind = match &input.cast {
                    InputCast::String => InputKind::Raw,
                    InputCast::Numeric => InputKind::Numeric,
                    InputCast::Float => InputKind::Float,
                    InputCast::Decimal { total, decimals } =>
                        InputKind::Decimal { total: *total, decimals: *decimals },
                    InputCast::Int { max_digits } => InputKind::Int { max_digits: *max_digits },
                    InputCast::Text { max } => InputKind::Text { max: *max },
                    InputCast::Char => InputKind::Char,
                };
                ctx.emit(Instruction::ReadLine(dst, prompt_reg, kind));
                ctx.wrote(&input.variable);
                Ok(())
            }
            Statement::Try(ts) => self.compile_try(ts, ctx),
            Statement::LifetimeEnd(lifetime_end) => {
                let name = &lifetime_end.variable_name;
                // A local keeps its register: whether this `\` runs is only
                // known at run time, so the slot is marked there and every
                // read of the name checks the mark. Dropping the binding here
                // refused a read after a `\` inside a branch that never ran
                // (ZYVM-005). File variables keep their own path below.
                if self.destroyed_locally(name, ctx) {
                    if let Ok(r) = ctx.get_reg(name) {
                        let nidx = self.intern_string(name) as u16;
                        ctx.emit(Instruction::DestroyLocal(r, nidx));
                        return Ok(());
                    }
                }
                if let Ok(r) = ctx.get_reg(name) {
                    ctx.emit(Instruction::LoadUnit(r));
                    ctx.register_map.remove(name);
                    ctx.dead.remove(name);
                    ctx.sure.remove(name);
                    if let Some(hot) = ctx.hot.remove(name) {
                        ctx.emit(Instruction::LoadUnit(hot.born));
                    }
                }
                // GLB-008: a file variable also lives in `global_vars`, so
                // dropping the register binding left the value reachable and
                // `\ x` did nothing at all — `>> x` after it printed the value
                // again. The global has to be ended at RUN time, because
                // whether the `\` executes is not decidable here: inside a
                // branch that never runs it destroys nothing.
                //
                // Only from `<main>`, which is the only body that WRITES a file
                // variable too: anywhere else the name is that body's own copy,
                // and it was ended above. Without the guard a lambda's `\ x`
                // ended the file's `x` (GLB-055; MEM-6: a lambda writes only
                // what it declares).
                if ctx.name == "<main>" {
                    if let Some(&gidx) = self.file_var_map.get(name) {
                        let nidx = self.intern_string(name) as u16;
                        ctx.emit(Instruction::DestroyGlobal(gidx, nidx));
                    }
                }
                // A name that is module state is the module's, and so is its
                // end (GLB-120, decided 2026-10-11): every function of the
                // module finds it destroyed until one of them assigns it. It
                // has no register — a parameter or a lambda's capture of that
                // name does, and was ended above as the local it is — so this
                // `\` used to emit nothing at all, and the next line read the
                // value. The slot is marked at run time, like a file variable's.
                if ctx.get_reg(name).is_err() && !ctx.params.contains(name) {
                    if let Some(&gidx) = self.global_var_map.get(name) {
                        let nidx = self.intern_string(name) as u16;
                        ctx.emit(Instruction::DestroyGlobal(gidx, nidx));
                    }
                }
                Ok(())
            }
            Statement::CliArgsCapture(cap) => {
                let dst = ctx.alloc_reg(&cap.variable_name)?;
                ctx.emit(Instruction::LoadCliArgs(dst));
                ctx.wrote(&cap.variable_name);
                Ok(())
            }
            Statement::SetNumeralMode { base, .. } => {
                ctx.emit(Instruction::SetNumeralMode(*base));
                Ok(())
            }
            Statement::Sleep(s) => {
                let r_ms = self.compile_expr(&s.duration, ctx)?;
                ctx.emit(Instruction::Sleep(r_ms));
                Ok(())
            }
            Statement::ClearScreen(_) => {
                ctx.emit(Instruction::ClearScreen);
                Ok(())
            }
            Statement::KeyInput(ki) => {
                let dst = if let Ok(r) = ctx.get_reg(&ki.variable) {
                    r
                } else {
                    ctx.alloc_reg(&ki.variable)?
                };
                match &ki.modifiers {
                    None => { ctx.emit(Instruction::ReadKey(dst, ki.blocking)); }
                    Some(m) => {
                        let mods = if let Ok(r) = ctx.get_reg(m) { r } else { ctx.alloc_reg(m)? };
                        ctx.emit(Instruction::ReadKeyMods(dst, mods, ki.blocking));
                        ctx.wrote(m);
                    }
                }
                ctx.wrote(&ki.variable);
                Ok(())
            }
            Statement::OutputPos(op) if op.caret => {
                // `>>~ (row, col)` with nothing to print: the cursor (D-16).
                // The slots are checked as `>>~` checks them; a lone one is a
                // place held in a variable, checked by `ShowCursor` itself.
                let r_pos = if let [Some(lone)] = op.slots.as_slice() {
                    self.compile_expr(lone, ctx)?
                } else {
                    let mut slot_regs = Vec::with_capacity(2);
                    for slot in op.slots.iter().flatten() {
                        let r = self.compile_expr(slot, ctx)?;
                        ctx.emit(Instruction::OutputSlotCheck(r, false));
                        slot_regs.push(r);
                    }
                    let r_pos = ctx.alloc_temp()?;
                    ctx.emit(Instruction::MakeTuple(r_pos, slot_regs));
                    r_pos
                };
                ctx.emit(Instruction::ShowCursor(r_pos));
                Ok(())
            }
            Statement::OutputPos(op) => {
                // Compile each slot: None → LoadUnit, Some(expr) → compile expr
                let mut slot_regs = Vec::with_capacity(op.slots.len());
                let lone_slot = op.slots.len() == 1;
                for slot in &op.slots {
                    let r = match slot {
                        None => {
                            let r = ctx.alloc_temp()?;
                            ctx.emit(Instruction::LoadUnit(r));
                            r
                        }
                        Some(expr) => {
                            // Checked as soon as it is evaluated, as the
                            // tree-walker does: a written slot is an Int, and
                            // only a lone one may carry the dense tuple.
                            let r = self.compile_expr(expr, ctx)?;
                            ctx.emit(Instruction::OutputSlotCheck(r, lone_slot));
                            r
                        }
                    };
                    slot_regs.push(r);
                }
                let r_pos = ctx.alloc_temp()?;
                ctx.emit(Instruction::MakeTuple(r_pos, slot_regs));
                let mut regs = Vec::new();
                for item in &op.items {
                    regs.push(self.compile_expr(item, ctx)?);
                }
                ctx.emit(Instruction::PrintAt(r_pos, regs));
                Ok(())
            }
            Statement::TuiBlock(tb) => {
                ctx.emit(Instruction::EnterTui);
                let scope = ctx.save_scope();
                self.compile_block(&tb.body, ctx)?;
                ctx.leave_scope(scope);
                ctx.emit(Instruction::ExitTui);
                Ok(())
            }
        }
    }

    fn compile_block(
        &mut self,
        block: &Block,
        ctx: &mut FunctionCtx,
    ) -> Result<(), CompileError> {
        for stmt in &block.statements {
            self.compile_stmt(stmt, ctx)?;
        }
        Ok(())
    }

    /// `r_cmp = (r_val == n)` for an integer pattern. The immediate form only
    /// when `n` fits it: `*n as i32` truncated a larger literal, so `3000000000`
    /// never matched itself and matched `-1294967296` instead (step P4-2).
    fn emit_int_eq(&mut self, ctx: &mut FunctionCtx, r_cmp: Reg, r_val: Reg, n: i64)
        -> Result<(), CompileError>
    {
        if let Ok(small) = i32::try_from(n) {
            ctx.emit(Instruction::CmpEqImm(r_cmp, r_val, small));
        } else {
            let r_n = ctx.alloc_temp()?;
            ctx.emit(Instruction::LoadInt(r_n, n));
            ctx.emit(Instruction::CmpEq(r_cmp, r_val, r_n));
        }
        Ok(())
    }

    /// Whether a `\` of `name` in this body is tracked on its own register
    /// (ZYVM-005). A script's file variable is tracked as a global instead, but
    /// only in `<main>`: in any other body the name is a local copy — captured
    /// by a lambda, or a function's own — and its life is that body's.
    fn destroyed_locally(&self, name: &str, ctx: &FunctionCtx) -> bool {
        ctx.destroyable.contains(name)
            && (ctx.name != "<main>" || !self.file_var_map.contains_key(name))
    }

    /// Module state stays module state, mark or not (GLB-119): `n° = n + i`
    /// gave the module's `n` a register of its own, and the module's `n` was
    /// then overwritten with what that one summed (ZYVM-020).
    fn is_module_state(&self, name: &str, ctx: &FunctionCtx) -> bool {
        self.global_var_map.contains_key(name) && !ctx.params.contains(name)
    }

    /// The first use of the name a marked assignment writes.
    fn compile_first_use(
        &mut self,
        a: &zymbol_ast::Assignment,
        anchor: HotAnchor,
        ctx: &mut FunctionCtx,
    ) -> Result<(), CompileError> {
        if self.is_module_state(&a.name, ctx) {
            return Ok(());
        }
        if !ctx.in_scope(&a.name) {
            // The loops around have declared the names that live in one of
            // them (`enter_loop`), so what is left lives in the frame.
            let open = ctx.loop_stack.len();
            let depth = if anchor == HotAnchor::Above { open.saturating_sub(1) } else { open };
            ctx.declare_hot(&a.name, depth)?;
        }
        if let Some(born) = ctx.unborn(&a.name) {
            let reg = ctx.get_reg(&a.name)?;
            ctx.emit(Instruction::HotInit(reg, born, match a.neutral() {
                HotNeutral::Zero => zymbol_bytecode::HotNeutral::Int,
                HotNeutral::One => zymbol_bytecode::HotNeutral::IntOne,
                HotNeutral::EmptyArray => zymbol_bytecode::HotNeutral::Array,
                HotNeutral::EmptyText => zymbol_bytecode::HotNeutral::String,
            }));
            ctx.wrote(&a.name);
        }
        Ok(())
    }

    /// Where a loop starts, before its first pass: the hot names that live in
    /// it are not born yet, whatever the last time it ran left. Done here and
    /// not where the loop ends, because an `@:outer>` leaves it by another door
    /// — `@:a k:1..3 { @ i:1..3 { x° += i  >> x  @:a> } }` printed 1 2 3
    /// (GLB-189).
    fn enter_loop(&mut self, body: &Block, ctx: &mut FunctionCtx) -> Result<ScopeMark, CompileError> {
        let mark = ctx.save_scope();
        for (name, _) in zymbol_ast::HotNames::of_loop(body).here {
            if !ctx.in_scope(&name) && !self.is_module_state(&name, ctx) {
                let born = ctx.declare_hot(&name, ctx.loop_stack.len() + 1)?;
                ctx.emit(Instruction::LoadUnit(born));
            }
        }
        Ok(mark)
    }

    /// A read of `name`: when its first use may not have run, ask.
    fn check_born(&mut self, name: &str, ctx: &mut FunctionCtx) {
        if let Some(born) = ctx.unborn(name) {
            let idx = self.intern_string(name);
            ctx.emit(Instruction::HotCheck(born, idx));
        }
    }

    fn compile_assignment(
        &mut self,
        name: &str,
        value: &Expr,
        sugar: AssignSugar,
        ctx: &mut FunctionCtx,
    ) -> Result<(), CompileError> {
        // An edit in place reads its receiver without going through a read.
        if ctx.unborn(name).is_some() && starts_from(value, name) {
            self.check_born(name, ctx);
            ctx.wrote(name);
        }
        self.compile_assignment_inner(name, value, sugar, ctx)?;
        ctx.wrote(name);
        // Assigning a destroyed local gives it a life again (after the value is
        // computed, so a read of the name on the right still sees it dead).
        if self.destroyed_locally(name, ctx) {
            if let Ok(r) = ctx.get_reg(name) {
                ctx.emit(Instruction::Revive(r));
            }
        }
        Ok(())
    }

    fn compile_assignment_inner(
        &mut self,
        name: &str,
        value: &Expr,
        sugar: AssignSugar,
        ctx: &mut FunctionCtx,
    ) -> Result<(), CompileError> {
        // A bare `$` edit statement modifies its receiver, and a positional
        // tuple does not change. Every editing operator gets the check here,
        // once, on the receiver — because immutability is a property of the
        // value, not of the operator (forma/tuplas.zy § 6) — and BEFORE its
        // operands: the receiver is read first. `$~` used to be left to
        // `DeepSetInPlace`, which guards itself but runs after the operands, so
        // `t[1]$~ f()` on a tuple called `f` and then refused, where the other
        // two engines refuse without calling it.
        if sugar == AssignSugar::InPlaceEdit {
            if let Ok(r_recv) = ctx.get_reg(name) {
                let idx = self.intern_string(name);
                ctx.emit(Instruction::AssertMutable(r_recv, idx));
            } else if let Some(&g) = self.global_var_map.get(name) {
                // Module state has no register to look at, and went unchecked:
                // `tup$+ 4` inside a module appended to a tuple (ZYVM-016).
                // Loaded for the check alone and cleared at once — a reference
                // left behind would make the edit that follows copy.
                let idx = self.intern_string(name);
                let t = ctx.alloc_temp()?;
                ctx.emit(Instruction::LoadGlobal(t, g));
                ctx.emit(Instruction::AssertMutable(t, idx));
                ctx.emit(Instruction::LoadUnit(t));
            }
        }
        // An edit whose result goes back into its own receiver — `t[i]$~ v`,
        // `t$-[i]`, `t$+ v`, written as a statement or as `t = t…` — writes
        // into the receiver itself instead of a copy of it.
        //
        // Left to right still holds (GLB-115, decided 2026-10-10): the
        // receiver is read first, and an operand that writes it afterwards is
        // overwritten by the assignment. So a LOCAL is edited in place only
        // when nothing in the statement writes it through `<~` — otherwise its
        // read is pinned and the edit runs on that copy, as before. MODULE
        // STATE is loaded first, like any read, and `DetachGlobal` edits in
        // place only if the slot still holds the value that was loaded.
        let is_receiver = |e: &Expr| {
            matches!(e.unwrap_group(), Expr::Identifier(id) if id.name == name)
        };
        // A name that has a register AND is module state without being a
        // parameter — a loop variable or a destructured name that coincides
        // with the module's — is read from the register and written to the
        // slot, which the engines do not agree about (GLB-119, open). It keeps
        // the copying path, so this changes nothing there.
        let split = self.global_var_map.contains_key(name) && !ctx.params.contains(name);
        let own_local = ctx.get_reg(name).is_ok() && !ctx.pinned.contains(name) && !split;
        let state = if ctx.get_reg(name).is_err() {
            self.global_var_map.get(name).copied()
        } else {
            None
        };
        // A script's file variable is mirrored in a slot, written from `<main>`.
        let mirror = if ctx.name == "<main>" { self.file_var_map.get(name).copied() } else { None };
        let receiver_of = |root: &Expr| -> Receiver {
            if !is_receiver(root) {
                Receiver::Copy
            } else if own_local {
                Receiver::Own(mirror)
            } else if let Some(g) = state {
                Receiver::State(g)
            } else {
                Receiver::Copy
            }
        };
        match value.unwrap_group() {
            Expr::CollectionUpdate(cu) => {
                let root = match cu.target.unwrap_group() {
                    Expr::Index(ix) => Some(ix.array.as_ref()),
                    Expr::DeepIndex(di) => Some(di.array.as_ref()),
                    Expr::MemberAccess(ma) if !ma.is_module_access => Some(ma.object.as_ref()),
                    _ => None,
                };
                let receiver = root.map(receiver_of).unwrap_or(Receiver::Copy);
                if !matches!(receiver, Receiver::Copy) {
                    let in_place_name = (sugar == AssignSugar::InPlaceEdit).then_some(name);
                    let src = self.compile_collection_update_as(cu, in_place_name, receiver, ctx)?;
                    return self.store_to_name(name, src, ctx);
                }
            }
            Expr::CollectionRemoveAt(ra) => match receiver_of(&ra.collection) {
                Receiver::Own(mirror) => {
                    let reg = ctx.get_reg(name)?;
                    let r_idx = self.compile_expr(&ra.index, ctx)?;
                    if let Some(g) = mirror {
                        ctx.emit(Instruction::DetachGlobal(g, reg));
                    }
                    ctx.emit(Instruction::ArrayRemove(reg, r_idx));
                    if let Some(g) = mirror {
                        ctx.emit(Instruction::StoreGlobal(g, reg));
                    }
                    return Ok(());
                }
                Receiver::State(g) => {
                    let t = self.compile_expr(&ra.collection, ctx)?;
                    let r_idx = self.compile_expr(&ra.index, ctx)?;
                    Self::release_state_temps(g, &[t, r_idx], ctx);
                    ctx.emit(Instruction::DetachGlobal(g, t));
                    ctx.emit(Instruction::ArrayRemove(t, r_idx));
                    ctx.emit(Instruction::StoreGlobal(g, t));
                    return Ok(());
                }
                Receiver::Copy => {}
            },
            // `a$+[i] v` and `a$-[i..j]`, edited where they are, as `$-[i]`
            // above. They compiled to a copy of the receiver into a temporary,
            // the edit on the temporary and a store back: the array was held
            // twice while it was edited, so every insertion and every removal
            // of a run cost all of it (BUG-ZYE-014).
            Expr::CollectionInsert(ci) => match receiver_of(&ci.collection) {
                Receiver::Own(mirror) => {
                    let reg = ctx.get_reg(name)?;
                    let r_idx = self.compile_expr(&ci.index, ctx)?;
                    let r_elem = self.compile_expr(&ci.element, ctx)?;
                    if let Some(g) = mirror {
                        ctx.emit(Instruction::DetachGlobal(g, reg));
                    }
                    ctx.emit(Instruction::ArrayInsert(reg, r_idx, r_elem));
                    if let Some(g) = mirror {
                        ctx.emit(Instruction::StoreGlobal(g, reg));
                    }
                    return Ok(());
                }
                Receiver::State(g) => {
                    let t = self.compile_expr(&ci.collection, ctx)?;
                    let r_idx = self.compile_expr(&ci.index, ctx)?;
                    let r_elem = self.compile_expr(&ci.element, ctx)?;
                    Self::release_state_temps(g, &[t, r_idx, r_elem], ctx);
                    ctx.emit(Instruction::DetachGlobal(g, t));
                    ctx.emit(Instruction::ArrayInsert(t, r_idx, r_elem));
                    ctx.emit(Instruction::StoreGlobal(g, t));
                    return Ok(());
                }
                Receiver::Copy => {}
            },
            Expr::CollectionRemoveRange(cr) => match receiver_of(&cr.collection) {
                Receiver::Own(mirror) => {
                    let reg = ctx.get_reg(name)?;
                    let r_lo = self.compile_remove_range_bounds(cr, ctx)?;
                    if let Some(g) = mirror {
                        ctx.emit(Instruction::DetachGlobal(g, reg));
                    }
                    ctx.emit(Self::remove_range_instruction(cr, reg, r_lo));
                    if let Some(g) = mirror {
                        ctx.emit(Instruction::StoreGlobal(g, reg));
                    }
                    return Ok(());
                }
                Receiver::State(g) => {
                    let t = self.compile_expr(&cr.collection, ctx)?;
                    let r_lo = self.compile_remove_range_bounds(cr, ctx)?;
                    Self::release_state_temps(g, &[t, r_lo, r_lo + 1], ctx);
                    ctx.emit(Instruction::DetachGlobal(g, t));
                    ctx.emit(Self::remove_range_instruction(cr, t, r_lo));
                    ctx.emit(Instruction::StoreGlobal(g, t));
                    return Ok(());
                }
                Receiver::Copy => {}
            },
            // `a$++ x y` adds at the end. `ConcatBuild` builds a new collection
            // unless its destination is its base, and then it adds to it where
            // it is (GLB-118).
            Expr::ConcatBuild(cb) => match receiver_of(&cb.base) {
                Receiver::Own(mirror) => {
                    let reg = ctx.get_reg(name)?;
                    let mut item_regs = Vec::with_capacity(cb.items.len());
                    for item in &cb.items {
                        item_regs.push(self.compile_expr(item, ctx)?);
                    }
                    if let Some(g) = mirror {
                        ctx.emit(Instruction::DetachGlobal(g, reg));
                    }
                    ctx.emit(Instruction::ConcatBuild(reg, reg, item_regs));
                    if let Some(g) = mirror {
                        ctx.emit(Instruction::StoreGlobal(g, reg));
                    }
                    return Ok(());
                }
                Receiver::State(g) => {
                    let t = self.compile_expr(&cb.base, ctx)?;
                    let mut item_regs = Vec::with_capacity(cb.items.len());
                    for item in &cb.items {
                        item_regs.push(self.compile_expr(item, ctx)?);
                    }
                    let mut keep = vec![t];
                    keep.extend(&item_regs);
                    Self::release_state_temps(g, &keep, ctx);
                    ctx.emit(Instruction::DetachGlobal(g, t));
                    ctx.emit(Instruction::ConcatBuild(t, t, item_regs));
                    ctx.emit(Instruction::StoreGlobal(g, t));
                    return Ok(());
                }
                Receiver::Copy => {}
            },
            // `a = a$+ x$+ y`: all of them onto `a` where it is. Only the first
            // was, in a copy of its own (GLB-182). `AssertAppend` refuses each
            // element where its append would, before any is done, so a refusal
            // leaves `a` as it was.
            Expr::CollectionAppend(ca) if matches!(ca.collection.unwrap_group(), Expr::CollectionAppend(_)) => {
                let (root, elements) = append_chain(value);
                let (reg, slot) = match receiver_of(root) {
                    Receiver::Own(mirror) => (ctx.get_reg(name)?, mirror),
                    Receiver::State(g) => (self.compile_expr(root, ctx)?, Some(g)),
                    Receiver::Copy => (0, None),
                };
                if !matches!(receiver_of(root), Receiver::Copy) {
                    let mut regs = Vec::with_capacity(elements.len());
                    for element in &elements {
                        let r = self.compile_concat_parts(&[element], reg, ctx)?[0];
                        ctx.emit(Instruction::AssertAppend(reg, r));
                        regs.push(r);
                    }
                    if let Receiver::State(g) = receiver_of(root) {
                        Self::release_state_temps(g, &[&[reg], &regs[..]].concat(), ctx);
                    }
                    if let Some(g) = slot {
                        ctx.emit(Instruction::DetachGlobal(g, reg));
                    }
                    for r in regs {
                        ctx.emit(Instruction::ArrayPush(reg, r));
                    }
                    if let Some(g) = slot {
                        ctx.emit(Instruction::StoreGlobal(g, reg));
                    }
                    return Ok(());
                }
            }
            Expr::CollectionAppend(ca) => {
                if let Receiver::State(g) = receiver_of(&ca.collection) {
                    let t = self.compile_expr(&ca.collection, ctx)?;
                    let r_elem = self.compile_expr(&ca.element, ctx)?;
                    Self::release_state_temps(g, &[t, r_elem], ctx);
                    ctx.emit(Instruction::DetachGlobal(g, t));
                    ctx.emit(Instruction::ArrayPush(t, r_elem));
                    ctx.emit(Instruction::StoreGlobal(g, t));
                    return Ok(());
                }
            }
            // `s = s x y` adds to the end of a text. `ConcatStr` grows its left
            // operand's buffer only when its destination IS that operand; sent
            // to a fresh temporary and copied back, every append copied the
            // whole text, and building one cost the square of its length
            // (ZYVM-023). The chain is `((s x) y)`: its leftmost leaf is the
            // receiver, and the rest are appended to it one by one.
            Expr::Binary(bin) if bin.op == BinaryOp::Concat => {
                let (root, parts) = concat_chain(value);
                match receiver_of(root) {
                    Receiver::Own(mirror) => {
                        let reg = ctx.get_reg(name)?;
                        let part_regs = self.compile_concat_parts(&parts, reg, ctx)?;
                        if let Some(g) = mirror {
                            ctx.emit(Instruction::DetachGlobal(g, reg));
                        }
                        for r in part_regs {
                            ctx.emit(Instruction::ConcatStr(reg, reg, r));
                        }
                        if let Some(g) = mirror {
                            ctx.emit(Instruction::StoreGlobal(g, reg));
                        }
                        return Ok(());
                    }
                    Receiver::State(g) => {
                        let t = self.compile_expr(root, ctx)?;
                        let part_regs = self.compile_concat_parts(&parts, t, ctx)?;
                        let mut keep = vec![t];
                        keep.extend(&part_regs);
                        Self::release_state_temps(g, &keep, ctx);
                        ctx.emit(Instruction::DetachGlobal(g, t));
                        for r in part_regs {
                            ctx.emit(Instruction::ConcatStr(t, t, r));
                        }
                        ctx.emit(Instruction::StoreGlobal(g, t));
                        return Ok(());
                    }
                    Receiver::Copy => {}
                }
            }
            // `s = "{s}x"` is `s = s x` in another spelling (GLB-181).
            Expr::Literal(lit) => {
                if let zymbol_common::Literal::InterpolatedString(s) = &lit.value {
                    let rest = s.strip_prefix('{').and_then(|s| s.strip_prefix(name)).and_then(|s| s.strip_prefix('}'));
                    let own = own_local && !self.destroyed_locally(name, ctx);
                    if let (Some(rest), true) = (rest.filter(|r| !r.is_empty()), own || state.is_some()) {
                        let (reg, slot) = match state {
                            Some(g) => {
                                let t = ctx.alloc_temp()?;
                                ctx.emit(Instruction::LoadGlobal(t, g));
                                ctx.state_temps.push((g, t));
                                (t, Some(g))
                            }
                            None => (ctx.get_reg(name)?, mirror),
                        };
                        let rest = zymbol_common::Literal::InterpolatedString(rest.to_string());
                        let piece = self.compile_literal(&zymbol_ast::LiteralExpr { value: rest, span: lit.span }, ctx)?;
                        if let Some(g) = state {
                            Self::release_state_temps(g, &[reg, piece], ctx);
                        }
                        if let Some(g) = slot {
                            ctx.emit(Instruction::DetachGlobal(g, reg));
                        }
                        ctx.emit(Instruction::ConcatStr(reg, reg, piece));
                        if let Some(g) = slot {
                            ctx.emit(Instruction::StoreGlobal(g, reg));
                        }
                        return Ok(());
                    }
                }
            }
            _ => {}
        }
        // Optimise: arr = arr$+ elem → ArrayPush in-place (O(1), no clone).
        // Not when the statement writes `arr` through `<~`: the element is
        // evaluated before the push, and the push would land on what the call
        // wrote back — the receiver read after its operand.
        if let Expr::CollectionAppend(ca) = value.unwrap_group() {
            if let Expr::Identifier(ident) = ca.collection.unwrap_group() {
                if ident.name == name && !ctx.pinned.contains(name) {
                    if let Ok(arr_reg) = ctx.get_reg(name) {
                        let r_elem = self.compile_expr(&ca.element, ctx)?;
                        ctx.emit(Instruction::ArrayPush(arr_reg, r_elem));
                        return Ok(());
                    }
                }
            }
        }

        // `t[i]$~ val` written as a statement is desugared by the parser into
        // `t = t[i]$~ val`, so by the time it arrives here it looks exactly like
        // the functional `new = t[i]$~ val`. Only `sugar` still records which
        // one the programmer wrote, and the difference is not cosmetic: a
        // positional tuple must refuse the in-place form and allow the
        // functional one. The compiler used to drop the field, both forms
        // reached `DeepSet`, and the VM modified the tuple in silence (DM-16).
        let in_place = matches!(sugar, AssignSugar::InPlaceEdit);
        let src = match value.unwrap_group() {
            Expr::CollectionUpdate(cu) if in_place => {
                self.compile_collection_update_as(cu, Some(name), Receiver::Copy, ctx)?
            }
            _ => self.compile_expr(value, ctx)?,
        };
        self.store_to_name_with(name, src, ends_in_one_instruction(value), ctx)
    }

    /// `name = <src>`: where a value that is already in a register goes when a
    /// name is born or re-assigned — a module global, a script's file variable
    /// (written back from the file body), or a local register. Shared by `=` and
    /// by the `##Kind(m) =>` arm binding, which is a birth like any other.
    fn store_to_name(&mut self, name: &str, src: Reg, ctx: &mut FunctionCtx)
        -> Result<(), CompileError>
    {
        self.store_to_name_with(name, src, false, ctx)
    }

    /// `store_to_name`, told whether the value was computed by the last
    /// instruction emitted and nothing can jump past it (`retarget`). Then a
    /// local's value is written by that instruction itself instead of into a
    /// temporary that a `CopyReg` copies — one dispatch less for every such
    /// `x = expr` (2026-10-17).
    fn store_to_name_with(&mut self, name: &str, src: Reg, retarget: bool, ctx: &mut FunctionCtx)
        -> Result<(), CompileError>
    {
        // If this name is a module global var, emit StoreGlobal instead of local
        // register assign — unless it is a parameter, which shadows it.
        if !ctx.params.contains(name) {
            if let Some(&gvar_idx) = self.global_var_map.get(name) {
                ctx.emit(Instruction::StoreGlobal(gvar_idx, src));
                return Ok(());
            }
        }

        // A SCRIPT's file variable is written back ONLY from the file body, so
        // the functions that capture it see the current value. Inside a function
        // the assignment falls through to a local register and dies with the
        // call — which is the write isolation a lambda has, and what makes this
        // capture and not shared state.
        if ctx.name == "<main>" {
            if let Some(&gvar_idx) = self.file_var_map.get(name) {
                ctx.emit(Instruction::StoreGlobal(gvar_idx, src));
                // and fall through: the file body reads it from its own register
            }
        }

        // If re-assignment, get existing dst register; otherwise allocate new.
        let dst = if let Ok(existing) = ctx.get_reg(name) {
            existing
        } else {
            ctx.alloc_reg(name)?
        };
        if src != dst {
            // Only a temporary: a register some name holds is that name's
            // value, and writing over its producer would change the name.
            let src_is_temp = !ctx.register_map.values().any(|&r| r == src);
            let retargeted = retarget && src_is_temp
                && ctx.instructions.last_mut().is_some_and(|ins| !reads_what_it_writes(ins) && retarget_dst(ins, src, dst));
            if retarget && src_is_temp {
                ctx.elem_temps.retain(|&r| r != src);
            }
            if retarget && src_is_temp && !retargeted {
                // Written over the collection it was read from: sent straight
                // to `dst`, the collection would stay behind in `src`.
                ctx.emit(Instruction::MoveReg(dst, src));
            } else if !retargeted {
                ctx.emit(Instruction::CopyReg(dst, src));
            }
        }
        Ok(())
    }

    /// Where a form that gives a name its value WITHOUT an `=` writes it — a
    /// loop's variable, a destructured name — and the module slot that write
    /// has to reach.
    ///
    /// Inside a module, a name that is the module's state is that state
    /// however it gets its value (GLB-119, decided 2026-10-10): `@ n:1..3`
    /// and `[n, m] = …` write the module's `n` as `n = …` does. These forms
    /// used to give the name a register of its own, so the state went
    /// unwritten — and from then on reads came from the register and
    /// assignments went to the slot: `[n, m] = [7, 8]  n = n + 1  <~ n + m`
    /// answered 15. Such a name gets NO register: the value goes through a
    /// temporary into the slot, and every later read loads it from there.
    ///
    /// A parameter of the same name is the function's own (ZYVM-018), and so
    /// is a local that already has a register.
    fn binding_target(
        &mut self,
        name: &str,
        ctx: &mut FunctionCtx,
    ) -> Result<(Reg, Option<u16>), CompileError> {
        if let Ok(existing) = ctx.get_reg(name) {
            return Ok((existing, None));
        }
        if !ctx.params.contains(name) {
            if let Some(&slot) = self.global_var_map.get(name) {
                return Ok((ctx.alloc_temp()?, Some(slot)));
            }
        }
        Ok((ctx.alloc_reg(name)?, None))
    }

    /// What a binding does once its register holds the value — an iterator
    /// each turn, a destructured name: the module's slot gets it, and a name a
    /// `\` ended lives again, as `compile_assignment` does for `=`. Without the
    /// second half `\ x` then `@ x:1..3 { }` left `x` destroyed (GLB-147).
    fn finish_binding(&mut self, name: &str, reg: Reg, slot: Option<u16>, ctx: &mut FunctionCtx) {
        if let Some(g) = slot {
            ctx.emit(Instruction::StoreGlobal(g, reg));
        }
        if self.destroyed_locally(name, ctx) && ctx.get_reg(name).ok() == Some(reg) {
            ctx.emit(Instruction::Revive(reg));
        }
        if slot.is_none() {
            ctx.wrote(name);
        }
    }

    fn compile_destructure_assign(
        &mut self,
        d: &DestructureAssign,
        ctx: &mut FunctionCtx,
    ) -> Result<(), CompileError> {
        let r_rhs = self.compile_expr(&d.value, ctx)?;
        match &d.pattern {
            // The pattern is typed (L32) and its last item absorbs the remainder (L33).
            // Both rules match `Interpreter::bind_positional` in the tree-walker; the two
            // are compared verbatim by `zyq consensus`.
            DestructurePattern::Array(items) | DestructurePattern::Positional(items) => {
                let wants_tuple = matches!(&d.pattern, DestructurePattern::Positional(_));
                ctx.emit(Instruction::DestructureCheck(r_rhs, wants_tuple));

                let rest_at = items.iter().position(|i| matches!(i, DestructureItem::Rest(_)));
                // Items after a `*rest` are counted from the end, exactly as the
                // tree-walker's `trailing` does: their position from the front is not
                // known until run time.
                let trailing = rest_at.map_or(0, |p| items.len() - p - 1);
                let mut idx: i64 = 0;
                for (pos, item) in items.iter().enumerate() {
                    let absorbs = rest_at.is_none() && pos + 1 == items.len();
                    let after_rest = rest_at.is_some_and(|p| pos > p);
                    match item {
                        DestructureItem::Bind(name) => {
                            let (dst, slot) = self.binding_target(name, ctx)?;
                            if absorbs {
                                ctx.emit(Instruction::DestructureAbsorb(dst, r_rhs, (idx + 1) as u32));
                            } else {
                                if after_rest {
                                    // The trailing names are entitled to their
                                    // share only if the elements reach that far;
                                    // otherwise they are Unit and the rest keeps
                                    // everything (DM-24). Indexing from the end
                                    // unconditionally was what made
                                    // `[d0, *dR, d9] = [1,2]` give `d9=2` here
                                    // and `d9=` in the other two engines.
                                    let rest_from = rest_at.unwrap() as u32 + 1;
                                    ctx.emit(Instruction::DestructureTail(
                                        dst, r_rhs,
                                        (items.len() - pos) as u32,
                                        rest_from,
                                        trailing as u32,
                                    ));
                                } else {
                                    // A name with no element is Unit: a pattern
                                    // never fails on a length (L33).
                                    ctx.emit(Instruction::DestructureTail(dst, r_rhs, 0, (idx + 1) as u32, 0));
                                }
                            }
                            self.finish_binding(name, dst, slot, ctx);
                            idx += 1;
                        }
                        DestructureItem::Rest(name) => {
                            let (dst, slot) = self.binding_target(name, ctx)?;
                            ctx.emit(Instruction::DestructureRest(
                                dst, r_rhs, (idx + 1) as u32, trailing as u32,
                            ));
                            self.finish_binding(name, dst, slot, ctx);
                            idx += 1;
                        }
                        DestructureItem::Ignore => {
                            idx += 1;
                        }
                    }
                }
            }
            DestructurePattern::NamedTuple(fields) => {
                // Once, before the fields: the receiver has to be a dictionary,
                // and saying so here is what lets the per-field gets keep the
                // wording of a plain `d.k`.
                ctx.emit(Instruction::RequireDict(r_rhs));
                for (field, var_name) in fields {
                    let field_idx = self.intern_string(field);
                    let (dst, slot) = self.binding_target(var_name, ctx)?;
                    ctx.emit(Instruction::NamedTupleGet(dst, r_rhs, field_idx));
                    self.finish_binding(var_name, dst, slot, ctx);
                }
            }
        }
        Ok(())
    }

    fn compile_output(
        &mut self,
        output: &Output,
        ctx: &mut FunctionCtx,
    ) -> Result<(), CompileError> {
        for expr in &output.exprs {
            // `¶` is a Newline literal inside the expr list — detect it
            if let Expr::Literal(lit) = expr {
                if matches!(&lit.value, Literal::String(s) if s == "\n") {
                    ctx.emit(Instruction::PrintNewline);
                    continue;
                }
            }
            let reg = self.compile_expr(expr, ctx)?;
            ctx.emit(Instruction::Print(reg));
        }
        Ok(())
    }

    fn compile_if(
        &mut self,
        if_stmt: &IfStmt,
        ctx: &mut FunctionCtx,
    ) -> Result<(), CompileError> {
        // Collect all end-of-branch jumps to patch to `end_label`
        let mut end_patches: Vec<usize> = Vec::new();

        // ── Primary branch ──
        let cond_reg = self.compile_expr(&if_stmt.condition, ctx)?;
        let skip_then = ctx.emit_jump_cond_placeholder(cond_reg);
        let saved = ctx.save_scope();
        self.compile_block(&if_stmt.then_block, ctx)?;
        ctx.zero_new_vars(saved);
        let jump_to_end = ctx.emit_jump_placeholder();
        end_patches.push(jump_to_end);
        let next_label = ctx.current_label();
        ctx.patch_jump(skip_then, next_label);

        // ── Else-if branches ──
        for elif in &if_stmt.else_if_branches {
            let cond_reg = self.compile_expr(&elif.condition, ctx)?;
            let skip = ctx.emit_jump_cond_placeholder(cond_reg);
            let saved = ctx.save_scope();
            self.compile_block(&elif.block, ctx)?;
            ctx.zero_new_vars(saved);
            let j = ctx.emit_jump_placeholder();
            end_patches.push(j);
            let next_label = ctx.current_label();
            ctx.patch_jump(skip, next_label);
        }

        // ── Else ──
        if let Some(else_block) = &if_stmt.else_block {
            let saved = ctx.save_scope();
            self.compile_block(else_block, ctx)?;
            ctx.zero_new_vars(saved);
        }

        let end_label = ctx.current_label();
        for pos in end_patches {
            ctx.patch_jump(pos, end_label);
        }
        Ok(())
    }

    fn compile_loop(
        &mut self,
        lp: &Loop,
        ctx: &mut FunctionCtx,
    ) -> Result<(), CompileError> {
        // `@ (k, v):x { … }` desugars to `@ __zy_par:x { (k, v) = __zy_par; … }`,
        // which reuses the foreach compilation and the destructure compilation
        // unchanged. The only piece that is genuinely new is `IterNextPair`, which
        // hands a DICTIONARY over as `(clave, valor)` pairs — `@ k:d` still
        // yields keys (decision 8).
        if let Some(pattern) = &lp.iterator_pattern {
            let tmp = "__zy_par".to_string();
            let mut body = lp.body.clone();
            let span = lp.span;
            body.statements.insert(0, zymbol_ast::Statement::DestructureAssign(
                zymbol_ast::DestructureAssign {
                    pattern: pattern.clone(),
                    value: Box::new(Expr::Identifier(zymbol_ast::IdentifierExpr::new(tmp.clone(), span))),
                    span,
                },
            ));
            let desugared = zymbol_ast::Loop {
                condition: None,
                iterator_var: Some(tmp),
                iterator_pattern: None,
                iterable: lp.iterable.clone(),
                body,
                label: lp.label.clone(),
                span,
            };
            return self.compile_foreach_loop(&desugared, ctx);
        }

        // Four cases: infinite, while, range for-each, array for-each
        if lp.iterator_var.is_some() {
            // Check if iterable is a Range or an array/expression
            let is_range = lp.iterable.as_ref().is_some_and(|e| matches!(e.unwrap_group(), Expr::Range(_)));
            if is_range {
                self.compile_range_loop(lp, ctx)
            } else {
                self.compile_foreach_loop(lp, ctx)
            }
        } else if lp.condition.is_some() {
            // Which of TIMES and WHILE a `@ <expr>` loop is depends on the *value*
            // the specifier evaluates to, not on its syntactic shape: an Int is a
            // repeat count, anything else is a condition re-tested every pass. Two
            // shapes let us decide that statically; everything else must ask at
            // runtime, which is what compile_adaptive_loop emits.
            // (Look through user parens: `@(3)` parses as Group(Literal(3)).)
            let cond = lp.condition.as_ref().unwrap().unwrap_group();
            if matches!(cond, Expr::Literal(lit) if matches!(lit.value, Literal::Int(_))) {
                self.compile_times_loop(lp, ctx)
            } else if expr_is_always_bool(cond) {
                self.compile_while_loop(lp, ctx)
            } else {
                self.compile_adaptive_loop(lp, ctx)
            }
        } else {
            self.compile_infinite_loop(lp, ctx)
        }
    }

    fn compile_times_loop(
        &mut self,
        lp: &Loop,
        ctx: &mut FunctionCtx,
    ) -> Result<(), CompileError> {
        let n = if let Some(cond) = lp.condition.as_ref() {
            if let Expr::Literal(lit) = cond.unwrap_group() {
                if let Literal::Int(n) = lit.value { n } else { 0 }
            } else { 0 }
        } else { 0 };

        if n <= 0 {
            // Zero or negative: body never runs
            return Ok(());
        }

        // Compile as: r_i = 0; do { body } while ++r_i <= n - 1 — `n` is at
        // least 1, so the first pass needs no test.
        let r_i = ctx.alloc_temp()?;
        let r_end = ctx.alloc_temp()?;
        let r_fwd = ctx.alloc_temp()?;
        let r_one = ctx.alloc_temp()?;
        ctx.emit(Instruction::LoadInt(r_i, 0));
        ctx.emit(Instruction::LoadInt(r_end, n - 1));
        ctx.emit(Instruction::LoadInt(r_one, 1));
        ctx.emit(Instruction::LoadBool(r_fwd, true));

        let scope = self.enter_loop(&lp.body, ctx)?;
        let body_label = ctx.current_label();
        ctx.loop_stack.push(LoopCtx { break_patches: Vec::new(), continue_patches: Vec::new(), label: lp.label.clone(), try_depth: ctx.try_stack.len() });

        self.compile_block(&lp.body, ctx)?;

        let inc_label = ctx.current_label();
        ctx.emit(Instruction::RangeStep(r_i, r_end, r_one, r_fwd, body_label));

        let loop_end = ctx.current_label();

        let lctx = ctx.loop_stack.pop().unwrap();
        for pos in lctx.break_patches { ctx.patch_jump(pos, loop_end); }
        for pos in lctx.continue_patches { ctx.patch_jump(pos, inc_label); }
        ctx.leave_loop(scope);
        Ok(())
    }

    /// `@ <expr>` where the specifier's type is not known until it runs.
    ///
    /// The specifier is evaluated once up front and type-tested. If it is an Int
    /// the loop runs that many times (a negative count runs zero times) and the
    /// expression is never re-evaluated; otherwise it is re-evaluated and tested
    /// for truth on every pass. That is the tree-walker's rule, and the body is
    /// emitted once for both paths so break and continue keep a single target.
    fn compile_adaptive_loop(
        &mut self,
        lp: &Loop,
        ctx: &mut FunctionCtx,
    ) -> Result<(), CompileError> {
        let cond_expr = lp.condition.as_ref().unwrap();

        // Evaluate once, then decide which loop this is.
        let r_first = self.compile_expr(cond_expr, ctx)?;
        let r_n = ctx.alloc_temp()?;
        let r_is_times = ctx.alloc_temp()?;
        let r_i = ctx.alloc_temp()?;
        let r_cmp = ctx.alloc_temp()?;
        let r_zero = ctx.alloc_temp()?;
        let r_cond_val = ctx.alloc_temp()?;
        ctx.emit(Instruction::CopyReg(r_n, r_first));
        ctx.emit(Instruction::IsInt(r_is_times, r_n));
        ctx.emit(Instruction::LoadInt(r_i, 0));
        ctx.emit(Instruction::LoadInt(r_zero, 0));

        let scope = self.enter_loop(&lp.body, ctx)?;
        let loop_start = ctx.current_label();
        ctx.loop_stack.push(LoopCtx { break_patches: Vec::new(), continue_patches: Vec::new(), label: lp.label.clone(), try_depth: ctx.try_stack.len() });

        // TIMES path: i >= n → done. Falls through to the body otherwise.
        let to_while = ctx.emit_jump_if_not_placeholder(r_is_times);
        ctx.emit(Instruction::CmpGe(r_cmp, r_i, r_n));
        let exit_times = ctx.emit(Instruction::JumpIf(r_cmp, 0));
        let to_body = ctx.emit(Instruction::Jump(0));

        // WHILE path: re-evaluate the specifier and test it for truth. A value
        // that is neither a count nor a condition raises here rather than being
        // read through truthiness — this is also what catches it on the first
        // pass, since a non-Int specifier always arrives down this path.
        //
        // The first pass tests the value already evaluated to tell the two
        // kinds apart: evaluating the specifier again ran its calls one extra
        // time — `@ s() && c < 2 { … }` called `s` four times where it is
        // checked three (GLB-135). `r_i` counts the passes on this path too.
        let while_label = ctx.current_label();
        ctx.emit(Instruction::CmpEq(r_cmp, r_i, r_zero));
        let not_first = ctx.emit_jump_if_not_placeholder(r_cmp);
        ctx.emit(Instruction::CopyReg(r_cond_val, r_n));
        let to_check = ctx.emit(Instruction::Jump(0));
        let eval_label = ctx.current_label();
        let r_cond = self.compile_expr(cond_expr, ctx)?;
        ctx.emit(Instruction::CopyReg(r_cond_val, r_cond));
        let check_label = ctx.current_label();
        ctx.patch_jump(not_first, eval_label);
        ctx.patch_jump(to_check, check_label);
        let r_checked = ctx.alloc_temp()?;
        ctx.emit(Instruction::AsLoopCond(r_checked, r_cond_val));
        let exit_while = ctx.emit(Instruction::JumpIfNot(r_checked, 0));

        let body_label = ctx.current_label();
        self.compile_block(&lp.body, ctx)?;

        let inc_label = ctx.current_label();
        ctx.emit(Instruction::AddIntImm(r_i, r_i, 1));
        ctx.emit(Instruction::Jump(loop_start));

        let loop_end = ctx.current_label();
        ctx.patch_jump(to_while, while_label);
        ctx.patch_jump(to_body, body_label);
        ctx.patch_jump(exit_times, loop_end);
        ctx.patch_jump(exit_while, loop_end);

        let lctx = ctx.loop_stack.pop().unwrap();
        for pos in lctx.break_patches { ctx.patch_jump(pos, loop_end); }
        for pos in lctx.continue_patches { ctx.patch_jump(pos, inc_label); }
        ctx.leave_loop(scope);
        Ok(())
    }

    fn compile_infinite_loop(
        &mut self,
        lp: &Loop,
        ctx: &mut FunctionCtx,
    ) -> Result<(), CompileError> {
        let scope = self.enter_loop(&lp.body, ctx)?;
        let loop_start = ctx.current_label();
        ctx.loop_stack.push(LoopCtx {
            break_patches: Vec::new(),
            continue_patches: Vec::new(),
            label: lp.label.clone(),
            try_depth: ctx.try_stack.len(),
        });

        self.compile_block(&lp.body, ctx)?;
        ctx.emit(Instruction::Jump(loop_start));

        let loop_end = ctx.current_label();
        let lctx = ctx.loop_stack.pop().unwrap();
        for pos in lctx.break_patches {
            ctx.patch_jump(pos, loop_end);
        }
        for pos in lctx.continue_patches {
            ctx.patch_jump(pos, loop_start);
        }
        ctx.leave_loop(scope);
        Ok(())
    }

    fn compile_while_loop(
        &mut self,
        lp: &Loop,
        ctx: &mut FunctionCtx,
    ) -> Result<(), CompileError> {
        let cond_expr = lp.condition.as_ref().unwrap();
        let scope = self.enter_loop(&lp.body, ctx)?;
        let loop_start = ctx.current_label();

        ctx.loop_stack.push(LoopCtx {
            break_patches: Vec::new(),
            continue_patches: Vec::new(),
            label: lp.label.clone(),
            try_depth: ctx.try_stack.len(),
        });

        let cond_reg = self.compile_expr(cond_expr, ctx)?;
        let skip_body = ctx.emit_jump_if_not_placeholder(cond_reg);

        self.compile_block(&lp.body, ctx)?;
        ctx.emit(Instruction::Jump(loop_start));

        let loop_end = ctx.current_label();
        ctx.patch_jump(skip_body, loop_end);

        let lctx = ctx.loop_stack.pop().unwrap();
        for pos in lctx.break_patches {
            ctx.patch_jump(pos, loop_end);
        }
        for pos in lctx.continue_patches {
            ctx.patch_jump(pos, loop_start);
        }
        ctx.leave_loop(scope);
        Ok(())
    }

    fn compile_range_loop(
        &mut self,
        lp: &Loop,
        ctx: &mut FunctionCtx,
    ) -> Result<(), CompileError> {
        let iter_var = lp.iterator_var.as_ref().unwrap();
        let iterable = lp.iterable.as_ref().unwrap();

        // Expect `iterable` to be a Range expression: start..end
        let (start_expr, end_expr, step_expr_opt) = match iterable.unwrap_group() {
            Expr::Range(r) => (&r.start, &r.end, r.step.as_deref()),
            // Array for-each — Fase 4C
            _ => {
                return Err(CompileError::Unsupported(
                    "array for-each loop — VM Fase 4C".into(),
                ))
            }
        };

        // Allocate registers: r_i (named iterator), r_cnt (hidden counter),
        // r_end (inclusive bound), r_step, r_fwd.
        // L24/MM-11 (tree-walker parity): the loop advances a HIDDEN counter and
        // copies it into the named variable at the top of each iteration — so
        // the leftover value after the loop is the last executed one (never the
        // first out-of-range value), and body writes to the iterator variable
        // cannot alter the iteration.
        let turned = !ctx.in_scope(iter_var);
        let (r_i, i_slot) = self.binding_target(iter_var, ctx)?;
        let r_cnt = ctx.alloc_temp()?;
        let r_end = ctx.alloc_temp()?;
        let r_step = ctx.alloc_temp()?;
        let r_fwd = ctx.alloc_temp()?; // Bool: true = forward, false = reverse

        // Initialize: r_cnt = start, r_end = end
        let r_start_tmp = self.compile_expr(start_expr, ctx)?;
        ctx.emit(Instruction::CopyReg(r_cnt, r_start_tmp));
        let r_end_tmp = self.compile_expr(end_expr, ctx)?;
        ctx.emit(Instruction::CopyReg(r_end, r_end_tmp));

        // Compute step magnitude (always positive)
        if let Some(step_e) = step_expr_opt {
            let r_step_tmp = self.compile_expr(step_e, ctx)?;
            ctx.emit(Instruction::CopyReg(r_step, r_step_tmp));
            // A literal positive step needs no check; anything else is known
            // only at run time, and 0 or a negative one would never end.
            let literal_positive = matches!(
                step_e.unwrap_group(),
                Expr::Literal(lit) if matches!(lit.value, Literal::Int(n) if n > 0)
            );
            if !literal_positive {
                ctx.emit(Instruction::LoopStepCheck(r_step));
            }
        } else {
            ctx.emit(Instruction::LoadInt(r_step, 1));
        }
        // After the step, as the tree-walker checks them: a bound that is not
        // an Int would otherwise count in Floats (GLB-014 B).
        if ctx.get_reg_type(r_start_tmp) != StaticType::Int
            || ctx.get_reg_type(r_end_tmp) != StaticType::Int
        {
            ctx.emit(Instruction::LoopBoundsCheck(r_cnt, r_end));
        }

        // Detect direction: r_fwd = (r_cnt <= r_end)  → Bool
        ctx.emit(Instruction::CmpLe(r_fwd, r_cnt, r_end));

        // Range is INCLUSIVE and its direction is read from its bounds, so
        // the first pass always runs — `start` is within `start..end` either
        // way — and the only test is `RangeStep`'s, at the end of each pass.
        let scope = self.enter_loop(&lp.body, ctx)?;
        let body_label = ctx.current_label();

        ctx.loop_stack.push(LoopCtx {
            break_patches: Vec::new(),
            continue_patches: Vec::new(),
            label: lp.label.clone(),
            try_depth: ctx.try_stack.len(),
        });

        // Publish the counter into the named iterator variable (L24)
        ctx.emit(Instruction::CopyReg(r_i, r_cnt));
        self.finish_binding(iter_var, r_i, i_slot, ctx);

        self.compile_block(&lp.body, ctx)?;

        // continue label = start of increment, so @> increments before re-checking
        let inc_label = ctx.current_label();

        // Advance the hidden counter, up or down, and go round again while
        // it is within the bound.
        ctx.emit(Instruction::RangeStep(r_cnt, r_end, r_step, r_fwd, body_label));

        let loop_end = ctx.current_label();

        let lctx = ctx.loop_stack.pop().unwrap();
        for pos in lctx.break_patches {
            ctx.patch_jump(pos, loop_end);
        }
        // @> jumps to increment so r_i advances before condition re-eval
        for pos in lctx.continue_patches {
            ctx.patch_jump(pos, inc_label);
        }
        ctx.leave_loop(scope);
        if turned {
            ctx.dead.insert(iter_var.clone());
        }
        Ok(())
    }

    fn compile_break(
        &mut self,
        b: &Break,
        ctx: &mut FunctionCtx,
    ) -> Result<(), CompileError> {
        if ctx.loop_stack.is_empty() {
            return Err(CompileError::BreakOutsideLoop);
        }
        let target = Self::loop_target(ctx, b.label.as_deref(), "break")?;
        if self.end_exit_copy(ctx, target)? {
            return Ok(());
        }
        // Every `!?` between here and the loop is left by this jump.
        self.emit_try_exits(ctx, ctx.loop_stack[target].try_depth)?;
        let jump_pos = ctx.emit_jump_placeholder();
        ctx.loop_stack[target].break_patches.push(jump_pos);
        Ok(())
    }

    fn compile_continue(
        &mut self,
        c: &Continue,
        ctx: &mut FunctionCtx,
    ) -> Result<(), CompileError> {
        if ctx.loop_stack.is_empty() {
            return Err(CompileError::ContinueOutsideLoop);
        }
        let target = Self::loop_target(ctx, c.label.as_deref(), "continue")?;
        if self.end_exit_copy(ctx, target)? {
            return Ok(());
        }
        self.emit_try_exits(ctx, ctx.loop_stack[target].try_depth)?;
        // Emit a placeholder; each loop type resolves the correct target
        // (range/foreach → increment label, infinite/while → loop_start).
        let jump_pos = ctx.emit_jump_placeholder();
        ctx.loop_stack[target].continue_patches.push(jump_pos);
        Ok(())
    }

    /// A jump aimed outside the `:>` it is written in, in a copy emitted because
    /// something is leaving already: it ends that copy and nothing else. Says
    /// whether that is what this jump was.
    fn end_exit_copy(&mut self, ctx: &mut FunctionCtx, target: usize) -> Result<bool, CompileError> {
        let Some(&(at, _)) = ctx.exit_copies.last() else { return Ok(false) };
        if ctx.loop_stack[target].try_depth > at {
            return Ok(false);
        }
        self.emit_try_exits(ctx, at + 1)?;
        let jump = ctx.emit_jump_placeholder();
        ctx.exit_copies.last_mut().expect("looked at above").1.push(jump);
        Ok(true)
    }

    /// A `<~` in a `:>` — or a `$!!`, which is one — ends that `:>` and nothing
    /// else: what follows it in the block does not run, as `check` says
    /// (GLB-197), and what was already leaving goes on.
    fn leave_finally(&mut self, ctx: &mut FunctionCtx) -> Result<(), CompileError> {
        let at = ctx.try_stack.iter().rposition(|t| t.region == TryRegion::Finally).expect("asked by in_finally");
        self.emit_try_exits(ctx, at + 1)?;
        let jump = ctx.emit_jump_placeholder();
        ctx.finally_ends.last_mut().expect("a `:>` is being compiled").push(jump);
        Ok(())
    }

    /// The `:>` block itself; a `<~` in it lands at its end.
    fn compile_finally_block(&mut self, block: &zymbol_ast::Block, ctx: &mut FunctionCtx) -> Result<(), CompileError> {
        ctx.finally_ends.push(Vec::new());
        let scope = ctx.save_scope();
        let result = self.compile_block(block, ctx);
        ctx.leave_scope(scope);
        let ends = ctx.finally_ends.pop().expect("pushed above");
        let end = ctx.current_label();
        for pos in ends {
            ctx.patch_jump(pos, end);
        }
        result
    }

    /// The loop a jump is aimed at: the innermost one with the label, or the
    /// innermost one when there is no label.
    fn loop_target(ctx: &FunctionCtx, label: Option<&str>, what: &str) -> Result<usize, CompileError> {
        match label {
            Some(lbl) => ctx.loop_stack.iter()
                .rposition(|lctx| lctx.label.as_deref() == Some(lbl))
                .ok_or_else(|| CompileError::Unsupported(format!("{} label '{}' not found", what, lbl))),
            None => Ok(ctx.loop_stack.len() - 1),
        }
    }

    // ── Expression compilation ──────────────────────────────────────────────

    /// Compile an expression, returning the register that holds the result.
    fn compile_expr(
        &mut self,
        expr: &Expr,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        let before = (ctx.state_temps.len(), ctx.elem_temps.len());
        let r = self.compile_expr_inner(expr, ctx)?;
        match expr {
            // The name or the parentheses are the value itself.
            Expr::Identifier(_) | Expr::Literal(_) | Expr::Group(_) => {}
            // `dst_over` let go of the collection; what is left is an address.
            Expr::Unary(_) | Expr::Index(_) | Expr::DeepIndex(_) | Expr::MemberAccess(_)
            | Expr::CollectionLength(_) | Expr::CollectionSlice(_) => Self::forget_operands(before, r, ctx),
            Expr::Binary(bin) if !matches!(bin.op, BinaryOp::Eq | BinaryOp::Neq) => {
                Self::forget_operands(before, r, ctx)
            }
            _ => Self::let_go_of_operands(before, r, ctx),
        }
        Ok(r)
    }

    /// The module state and the elements read since the two lists were `from`
    /// long were operands of what has just been computed into `result`, and
    /// are not read again. A register that kept one was one more owner of the
    /// collection: `y = pila[1]`, `push(pila[-1])` or `d.a[1]` left it there,
    /// and the next edit of `pila` or `d.a` — here, or in the function called —
    /// copied all of it, every time (ZYVM-038).
    fn let_go_of_operands(from: (usize, usize), result: Reg, ctx: &mut FunctionCtx) {
        let state = ctx.state_temps[from.0..].iter().map(|&(_, r)| r);
        let held: Vec<Reg> = state.chain(ctx.elem_temps[from.1..].iter().copied()).collect();
        Self::forget_operands(from, result, ctx);
        for reg in held {
            if reg != result {
                ctx.emit(Instruction::LoadUnit(reg));
            }
        }
    }

    /// The same for operands that were numbers, booleans or text, or the
    /// operator refused them: there is no collection to let go of, and no loop
    /// pays for an instruction that does.
    fn forget_operands(from: (usize, usize), result: Reg, ctx: &mut FunctionCtx) {
        let state: Vec<_> = ctx.state_temps.drain(from.0..).filter(|&(_, r)| r == result).collect();
        ctx.state_temps.extend(state);
        let had = ctx.elem_temps[from.1..].contains(&result);
        ctx.elem_temps.truncate(from.1);
        if had {
            ctx.elem_temps.push(result);
        }
    }

    fn compile_expr_inner(
        &mut self,
        expr: &Expr,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        match expr {
            // Grouping parens are transparent
            Expr::Group(group) => self.compile_expr(&group.expr, ctx),
            Expr::Literal(lit) => self.compile_literal(lit, ctx),
            Expr::Identifier(id) => {
                if let Ok(r) = ctx.get_reg(&id.name) {
                    if self.destroyed_locally(&id.name, ctx) {
                        let nidx = self.intern_string(&id.name) as u16;
                        ctx.emit(Instruction::CheckAlive(r, nidx));
                    }
                    self.check_born(&id.name, ctx);
                    // Written through `<~` later in this statement: take its
                    // value now, where it is evaluated (ZYVM-015).
                    if ctx.pinned.contains(&id.name) {
                        let tmp = ctx.alloc_temp()?;
                        ctx.emit(Instruction::CopyReg(tmp, r));
                        return Ok(tmp);
                    }
                    return Ok(r);
                }
                // Fall back to global constant inlining (module-level consts in function bodies)
                if let Some(mc) = self.global_consts.get(&id.name).cloned() {
                    return self.emit_module_const(&mc, ctx);
                }
                // Fall back to module global variable (mutable state shared across calls)
                if let Some(&gvar_idx) = self.global_var_map.get(&id.name) {
                    let dst = ctx.alloc_temp()?;
                    ctx.emit(Instruction::LoadGlobal(dst, gvar_idx));
                    ctx.state_temps.push((gvar_idx, dst));
                    return Ok(dst);
                }
                // And then a SCRIPT's file variable, which a function captures:
                // read here, never written back (ERROR-ZYB-002).
                if let Some(&gvar_idx) = self.file_var_map.get(&id.name) {
                    let dst = ctx.alloc_temp()?;
                    ctx.emit(Instruction::LoadGlobal(dst, gvar_idx));
                    return Ok(dst);
                }
                // Named function used as first-class value: f = myFunc, arr$> myFunc, x |> myFunc
                //
                // BUG-ZYB-005: `module_scope` has to be consulted here for the
                // same reason `compile_call` consults it — inside a module body
                // a sibling function is in that map and not in
                // `function_index`, which only ever holds the main program's
                // names and `alias::exported` ones. Calling `_helper(x)` worked
                // and *passing* `_helper` did not, so a higher-order function
                // between modules ran under the tree-walker and the browser
                // engine and died under the VM — first noticed when a `.zyp`
                // was packaged, since a package defaults to `--vm`.
                if self.function_index.contains_key(&id.name)
                    || self.module_scope.contains_key(&id.name)
                {
                    // It captures nothing (MEM-2): the constants its body names
                    // are read where they are. It was compiled again as a
                    // closure over what the names in it meant HERE, so `f` was
                    // not equal to itself and a parameter of the caller took the
                    // place of a function `f` calls (GLB-200).
                    // Same precedence as `compile_call`: the qualified table
                    // first, the enclosing module's own names second.
                    let func_idx = *self
                        .function_index
                        .get(&id.name)
                        .or_else(|| self.module_scope.get(&id.name))
                        .unwrap();
                    let dst = ctx.alloc_temp()?;
                    ctx.emit(Instruction::MakeFunc(dst, func_idx));
                    return Ok(dst);
                }
                // In function bodies, defer to runtime (matches tree-walker behavior)
                if self.in_function_body {
                    let msg = format!("'{}' is undefined — did you mean '{}°' (hot definition)?", id.name, id.name);
                    let idx = self.intern_string(&msg);
                    let dst = ctx.alloc_temp()?;
                    ctx.emit(Instruction::RaiseError(idx));
                    return Ok(dst);
                }
                Err(CompileError::UndefinedVariable(id.name.clone()))
            }
            Expr::Binary(bin) => self.compile_binary(bin, ctx),
            Expr::Unary(un) => self.compile_unary(un, ctx),
            Expr::FunctionCall(call) => self.compile_call(call, ctx),
            Expr::Range(_) => Err(CompileError::Unsupported("range outside loop".into())),
            Expr::ArrayLiteral(arr) => self.compile_array_literal(arr, ctx),
            Expr::Tuple(t) => self.compile_tuple(t, ctx),
            Expr::NamedTuple(nt) => self.compile_named_tuple(nt, ctx),
            Expr::Index(idx) => self.compile_index(idx, ctx),
            Expr::MemberAccess(ma) => self.compile_member_access(ma, ctx),
            Expr::Match(m) => self.compile_match_expr(m, ctx),
            Expr::CollectionLength(cl) => self.compile_collection_length(cl, ctx),
            Expr::CollectionAppend(ca) => self.compile_collection_append(ca, ctx),
            Expr::CollectionInsert(ci) => self.compile_collection_insert(ci, ctx),
            Expr::CollectionRemoveValue(cv) => self.compile_collection_remove_value(cv, ctx),
            Expr::CollectionRemoveAll(ca) => self.compile_collection_remove_all(ca, ctx),
            Expr::CollectionRemoveAt(cr) => self.compile_collection_remove(cr, ctx),
            Expr::CollectionRemoveRange(cr) => self.compile_collection_remove_range(cr, ctx),
            Expr::CollectionFindAll(op) => {
                let r_coll = self.compile_expr(&op.collection, ctx)?;
                let r_val  = self.compile_expr(&op.value, ctx)?;
                let dst    = ctx.alloc_temp()?;
                ctx.emit(Instruction::StrFindPos(dst, r_coll, r_val));
                ctx.set_reg_type(dst, StaticType::Unknown);
                Ok(dst)
            }
            Expr::CollectionContains(cc) => self.compile_collection_contains(cc, ctx),
            Expr::CollectionUpdate(cu) => self.compile_collection_update(cu, ctx),
            Expr::CollectionSlice(cs) => self.compile_collection_slice(cs, ctx),
            Expr::CollectionMap(cm) => self.compile_collection_map(cm, ctx),
            Expr::CollectionFilter(cf) => self.compile_collection_filter(cf, ctx),
            Expr::CollectionReduce(cr2) => self.compile_collection_reduce(cr2, ctx),
            Expr::CollectionSortAsc(cs) => self.compile_collection_sort(cs, ctx),
            Expr::CollectionSortDesc(cs) => self.compile_collection_sort(cs, ctx),
            Expr::CollectionSortCustom(cs) => self.compile_collection_sort(cs, ctx),
            Expr::Lambda(lam) => self.compile_lambda(lam, ctx),
            Expr::NumericEval(ne) => {
                let r = self.compile_expr(&ne.expr, ctx)?;
                let dst = ctx.alloc_temp()?;
                ctx.emit(Instruction::NumericEval(dst, r));
                Ok(dst)
            }
            // The operand compiles like any other expression.
            //
            // There used to be a special case mirroring one in the tree-walker:
            // an identifier with no register and no global constant compiled to
            // `LoadUnit`, so `nonexistent#?` answered `("##_", 0, Unit)` rather
            // than erroring. It is unreachable — the semantic analyzer refuses
            // an undefined name before anything compiles — and what it did reach
            // was a NAMED FUNCTION, which has neither a register nor a global
            // constant, so `f#?` reported that a function was Unit while
            // `g = f` then `g#?` reported `##(), 2` (GAP-ZYB-009 § 6, D-4).
            Expr::TypeMetadata(tm) => {
                let r = self.compile_expr(&tm.expr, ctx)?;
                let dst = ctx.alloc_temp()?;
                ctx.emit(Instruction::TypeOf(dst, r));
                Ok(dst)
            }
            Expr::BaseConversion(bc) => {
                let r = self.compile_expr(&bc.expr, ctx)?;
                let dst = ctx.alloc_temp()?;
                let radix: u8 = match bc.prefix {
                    BasePrefix::Binary  => 2,
                    BasePrefix::Octal   => 8,
                    BasePrefix::Decimal => 10,
                    BasePrefix::Hex     => 16,
                    BasePrefix::Char    => 0, // the bare bars: the character (D-25)
                };
                ctx.emit(Instruction::BaseConvert(dst, r, radix));
                Ok(dst)
            }
            Expr::BashExec(be) => self.compile_bash_exec(be, ctx),
            Expr::Format(fe) => self.compile_format(fe, ctx),
            Expr::Round(r) => {
                let src = self.compile_expr(&r.expr, ctx)?;
                let dst = ctx.alloc_temp()?;
                ctx.set_reg_type(dst, StaticType::Float);
                match &r.precision {
                    zymbol_ast::Precision::Literal(n) => {
                        ctx.emit(Instruction::RoundFloat(dst, src, *n))
                    }
                    zymbol_ast::Precision::Dynamic(e) => {
                        let pr = self.compile_expr(e, ctx)?;
                        ctx.emit(Instruction::RoundFloatDyn(dst, src, pr))
                    }
                };
                Ok(dst)
            }
            Expr::Trunc(t) => {
                let src = self.compile_expr(&t.expr, ctx)?;
                let dst = ctx.alloc_temp()?;
                ctx.set_reg_type(dst, StaticType::Float);
                match &t.precision {
                    zymbol_ast::Precision::Literal(n) => {
                        ctx.emit(Instruction::TruncFloat(dst, src, *n))
                    }
                    zymbol_ast::Precision::Dynamic(e) => {
                        let pr = self.compile_expr(e, ctx)?;
                        ctx.emit(Instruction::TruncFloatDyn(dst, src, pr))
                    }
                };
                Ok(dst)
            }
            Expr::ErrorConstruct(e) => {
                let msg = self.compile_expr(&e.message, ctx)?;
                let kind = self.intern_string(&e.kind);
                let dst = ctx.alloc_temp()?;
                ctx.emit(Instruction::MakeError(dst, kind, msg));
                Ok(dst)
            }
            Expr::ErrorCheck(ec) => {
                let src = self.compile_expr(&ec.expr, ctx)?;
                let dst = ctx.alloc_temp()?;
                ctx.emit(Instruction::IsError(dst, src));
                Ok(dst)
            }
            Expr::ErrorPropagate(ep) => {
                // expr$!! — if value is an error, return it early from the current function
                let r_val = self.compile_expr(&ep.expr, ctx)?;
                let r_is_err = ctx.alloc_temp()?;
                ctx.emit(Instruction::IsError(r_is_err, r_val));
                let skip = ctx.emit_jump_if_not_placeholder(r_is_err);
                // The same way out as a `<~`: it crosses the same `!?`, and
                // inside a `:>` it ends it (BUG-ZYB-011).
                if ctx.in_finally() {
                    self.leave_finally(ctx)?;
                } else if !ctx.try_stack.is_empty() {
                    let held = ctx.alloc_temp()?;
                    ctx.emit(Instruction::CopyReg(held, r_val));
                    self.emit_try_exits(ctx, 0)?;
                    ctx.emit(Instruction::Return(held));
                } else {
                    ctx.emit(Instruction::Return(r_val));
                }
                let after = ctx.current_label();
                ctx.patch_jump(skip, after);
                Ok(r_val)
            }
            // ── 4F: Pipe operator (value |> callable(_, args)) ────────────────
            Expr::Pipe(pipe) => {
                // Evaluate the piped value first
                let r_val = self.compile_expr(&pipe.left, ctx)?;
                // Evaluate the callable
                let r_fn = self.compile_expr(&pipe.callable, ctx)?;
                ctx.emit(Instruction::CallableCheck(r_fn, true));
                // Build argument list: _ → r_val, Expr(e) → compile(e)
                let mut arg_regs = Vec::with_capacity(pipe.arguments.len());
                for arg in &pipe.arguments {
                    match arg {
                        zymbol_ast::PipeArg::Placeholder => arg_regs.push(r_val),
                        zymbol_ast::PipeArg::Expr(e) => {
                            arg_regs.push(self.compile_expr(e, ctx)?);
                        }
                    }
                }
                let dst = ctx.alloc_temp()?;
                ctx.emit(Instruction::CallDynamic(dst, r_fn, arg_regs));
                Ok(dst)
            }
            // ── 4H: Execute expression </ file.zy /> → Execute instruction ──
            Expr::Execute(exec) => {
                // Resolve the path from the file the `</` is written in — the
                // module's directory inside a module (GLB-017 I, 2026-09-26) —
                // and from base_dir in the program itself. Absolute paths are
                // used as-is.
                // `is_absolute` rather than a leading `/`: on Windows `D:\lib\x.zy`
                // is absolute and has no leading slash, so testing for one filed it
                // as relative and joined it onto base_dir, producing nonsense.
                let abs_path = if std::path::Path::new(&exec.path).is_absolute() {
                    exec.path.clone()
                } else if let Some(base) = self.cur_dir.as_ref().or(self.base_dir.as_ref()) {
                    base.join(&exec.path).to_string_lossy().to_string()
                } else {
                    exec.path.clone()
                };
                // The resolved path, and nothing else: the VM hands it to the
                // runner the CLI installed (GLB-017 I). It used to be a shell
                // command, `zymbol run "<path>"`, which ran whatever `zymbol`
                // was first on the PATH, always in the tree-walker, and let a
                // `"` in the path out of its quotes.
                // The first part is the path; the rest are the subscript's
                // arguments, one literal each (D10).
                let mut parts = vec![BuildPart::Lit(self.intern_string(&abs_path))];
                for arg in &exec.args {
                    parts.push(BuildPart::Lit(self.intern_string(arg)));
                }
                let dst = ctx.alloc_temp()?;
                ctx.emit(Instruction::Execute(dst, parts));
                ctx.set_reg_type(dst, StaticType::String);
                Ok(dst)
            }
            // ── String modification operators ──────────────────────────────
            Expr::StringRepeat(op) => {
                let r_str = self.compile_expr(&op.string, ctx)?;
                let r_n   = self.compile_expr(&op.count, ctx)?;
                let dst   = ctx.alloc_temp()?;
                ctx.emit(Instruction::StrRepeat(dst, r_str, r_n));
                ctx.set_reg_type(dst, StaticType::String);
                Ok(dst)
            }

            Expr::StringReplace(op) => {
                let r_str = self.compile_expr(&op.string, ctx)?;
                let r_pat = self.compile_expr(&op.pattern, ctx)?;
                let r_rep = self.compile_expr(&op.replacement, ctx)?;
                let dst   = ctx.alloc_temp()?;
                if let Some(count_expr) = &op.count {
                    let r_n = self.compile_expr(count_expr, ctx)?;
                    ctx.emit(Instruction::StrReplaceN(dst, r_str, r_pat, r_rep, r_n));
                } else {
                    ctx.emit(Instruction::StrReplace(dst, r_str, r_pat, r_rep));
                }
                ctx.set_reg_type(dst, StaticType::String);
                Ok(dst)
            }

            Expr::StringSplit(op) => {
                let r_str = self.compile_expr(&op.string, ctx)?;
                let r_del = self.compile_expr(&op.delimiter, ctx)?;
                let dst   = ctx.alloc_temp()?;
                ctx.emit(Instruction::StrSplit(dst, r_str, r_del));
                Ok(dst)
            }

            Expr::ConcatBuild(op) => {
                let r_base = self.compile_expr(&op.base, ctx)?;
                let mut item_regs = Vec::with_capacity(op.items.len());
                for item in &op.items {
                    item_regs.push(self.compile_expr(item, ctx)?);
                }
                let dst = ctx.alloc_temp()?;
                ctx.emit(Instruction::ConcatBuild(dst, r_base, item_regs));
                Ok(dst)
            }

            Expr::NumericCast(cast) => {
                let r_src = self.compile_expr(&cast.expr, ctx)?;
                let dst = ctx.alloc_temp()?;
                match cast.kind {
                    CastKind::ToFloat => {
                        ctx.emit(Instruction::IntToFloat(dst, r_src));
                        ctx.set_reg_type(dst, StaticType::Float);
                    }
                    CastKind::ToIntRound => {
                        ctx.emit(Instruction::FloatToIntRound(dst, r_src));
                        ctx.set_reg_type(dst, StaticType::Int);
                    }
                    CastKind::ToIntTrunc => {
                        ctx.emit(Instruction::FloatToIntTrunc(dst, r_src));
                        ctx.set_reg_type(dst, StaticType::Int);
                    }
                }
                Ok(dst)
            }

            Expr::DeepIndex(di) => self.compile_deep_index(di, ctx),
            Expr::FlatExtract(fe) => self.compile_flat_extract(fe, ctx),
            Expr::StructuredExtract(se) => self.compile_structured_extract(se, ctx),
            Expr::TerminalSize(_) => {
                let dst = ctx.alloc_temp()?;
                ctx.emit(Instruction::QueryTerminalSize(dst));
                Ok(dst)
            }
        }
    }

    // ── Nav-index helpers ────────────────────────────────────────────────────

    /// Compile a single nav-path starting from `r_base` register.
    /// Returns the register holding the final value.
    /// Returns Err if any step uses a range (range steps require dynamic loops).
    /// Scalar-only nav path: chain of plain ArrayGet, returns final register.
    /// Used by DeepIndexExpr (which guarantees no range steps by AST design).
    fn compile_nav_path(
        &mut self,
        r_base: Reg,
        mark: usize,
        path: &zymbol_ast::NavPath,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        let mut current = r_base;
        for step in &path.steps {
            let r_idx = self.compile_expr(&step.index, ctx)?;
            ctx.emit(Instruction::NavStepCheck(current, r_idx));
            let dst = ctx.dst_over(current, mark)?;
            ctx.emit(Instruction::ArrayGet(dst, current, r_idx));
            ctx.elem_temps.push(dst);
            current = dst;
        }
        Ok(current)
    }

    /// Compile a nav path segment, pushing all result value(s) into `r_collect`.
    /// Handles range steps by emitting an inline counted loop; recurses for
    /// additional steps after the range (fan-out semantics).
    fn compile_nav_path_collect(
        &mut self,
        r_base: Reg,
        steps: &[zymbol_ast::NavStep],
        r_collect: Reg,
        ctx: &mut FunctionCtx,
    ) -> Result<(), CompileError> {
        // Find first step that carries a range (..)
        let range_pos = steps.iter().position(|s| s.range_end.is_some());

        match range_pos {
            None => {
                // All plain steps: descend and push single value
                let mut current = r_base;
                for step in steps {
                    let r_idx = self.compile_expr(&step.index, ctx)?;
                    ctx.emit(Instruction::NavStepCheck(current, r_idx));
                    let dst = ctx.alloc_temp()?;
                    ctx.emit(Instruction::ArrayGet(dst, current, r_idx));
                    ctx.elem_temps.push(dst);
                    current = dst;
                }
                ctx.emit(Instruction::ArrayPush(r_collect, current));
                Ok(())
            }
            Some(k) => {
                // Apply plain prefix steps 0..k
                let mut r_mid = r_base;
                for step in &steps[..k] {
                    let r_idx = self.compile_expr(&step.index, ctx)?;
                    ctx.emit(Instruction::NavStepCheck(r_mid, r_idx));
                    let dst = ctx.alloc_temp()?;
                    ctx.emit(Instruction::ArrayGet(dst, r_mid, r_idx));
                    ctx.elem_temps.push(dst);
                    r_mid = dst;
                }

                // Range step at k: loop i from start..=end (1-based, inclusive)
                let range_step = &steps[k];
                let r_start_tmp = self.compile_expr(&range_step.index, ctx)?;
                let r_end_tmp   = self.compile_expr(range_step.range_end.as_ref().unwrap(), ctx)?;

                // `NavRangeCheck(r_i)` reads `r_i + 1` for the end.
                let (r_i, r_end) = ctx.alloc_temp_pair()?;
                let r_cmp  = ctx.alloc_temp()?;
                let r_step = ctx.alloc_temp()?;
                let r_zero = ctx.alloc_temp()?;
                let r_diff = ctx.alloc_temp()?;
                ctx.emit(Instruction::CopyReg(r_i, r_start_tmp));
                ctx.emit(Instruction::CopyReg(r_end, r_end_tmp));
                // Both bounds, before anything walks them: `r_end == r_i + 1`
                // holds because the two were allocated back to back above.
                ctx.emit(Instruction::NavRangeCheck(r_i));
                ctx.emit(Instruction::LoadInt(r_zero, 0));

                // D3: a nav range written from a higher position to a lower one
                // BUILDS, by reversing — `v[1>3..1]` walks positions 3, 2 and 1
                // in that order, the same way `a$[3..1]` reads. The direction is
                // a run-time value, so the counter walks by a STEP of +1 or -1
                // decided here, rather than by a hard-coded increment.
                ctx.emit(Instruction::LoadInt(r_step, 1));
                ctx.emit(Instruction::CmpGt(r_cmp, r_i, r_end));
                let asc_patch = ctx.emit_jump_if_not_placeholder(r_cmp);
                ctx.emit(Instruction::LoadInt(r_step, -1));
                let after_step = ctx.current_label();
                ctx.patch_jump(asc_patch, after_step);

                let loop_start = ctx.current_label();
                // Done when `(i - end) * step > 0`: one test that reads both
                // directions, since the step carries the sign.
                ctx.emit(Instruction::SubInt(r_diff, r_i, r_end));
                ctx.emit(Instruction::MulInt(r_diff, r_diff, r_step));
                ctx.emit(Instruction::CmpGt(r_cmp, r_diff, r_zero));
                let exit_patch = ctx.emit(Instruction::JumpIf(r_cmp, 0));

                // Get element at loop counter r_i
                let r_elem = ctx.alloc_temp()?;
                ctx.emit(Instruction::ArrayGet(r_elem, r_mid, r_i));
                ctx.elem_temps.push(r_elem);

                // Recurse: apply remaining steps steps[k+1..] to r_elem
                self.compile_nav_path_collect(r_elem, &steps[k + 1..], r_collect, ctx)?;

                ctx.emit(Instruction::AddInt(r_i, r_i, r_step));
                ctx.emit(Instruction::Jump(loop_start));

                let loop_end = ctx.current_label();
                ctx.patch_jump(exit_patch, loop_end);
                Ok(())
            }
        }
    }

    fn compile_deep_index(
        &mut self,
        di: &DeepIndexExpr,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        let mark = ctx.live_temps.len();
        let r_arr = self.compile_expr(&di.array, ctx)?;
        self.compile_nav_path(r_arr, mark, &di.path, ctx)
    }

    fn compile_flat_extract(
        &mut self,
        fe: &FlatExtractExpr,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        let r_arr    = self.compile_expr(&fe.array, ctx)?;
        let r_result = ctx.alloc_temp()?;
        ctx.emit(Instruction::NewArray(r_result));
        for path in &fe.paths {
            self.compile_nav_path_collect(r_arr, &path.steps, r_result, ctx)?;
        }
        Ok(r_result)
    }

    fn compile_structured_extract(
        &mut self,
        se: &StructuredExtractExpr,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        let r_arr   = self.compile_expr(&se.array, ctx)?;
        let r_outer = ctx.alloc_temp()?;
        ctx.emit(Instruction::NewArray(r_outer));
        for group in &se.groups {
            let r_inner = ctx.alloc_temp()?;
            ctx.emit(Instruction::NewArray(r_inner));
            for path in &group.paths {
                self.compile_nav_path_collect(r_arr, &path.steps, r_inner, ctx)?;
            }
            ctx.emit(Instruction::ArrayPush(r_outer, r_inner));
        }
        Ok(r_outer)
    }

    fn compile_literal(
        &mut self,
        lit: &LiteralExpr,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        let dst = ctx.alloc_temp()?;
        match &lit.value {
            // `##_` — the Unit literal. `LoadUnit` already existed: the value
            // was reachable long before it could be written.
            Literal::Unit => {
                ctx.emit(Instruction::LoadUnit(dst));
                ctx.set_reg_type(dst, StaticType::Unknown);
            }
            Literal::Int(n) => {
                ctx.emit(Instruction::LoadInt(dst, *n));
                ctx.set_reg_type(dst, StaticType::Int);
            }
            Literal::Float(n) => {
                ctx.emit(Instruction::LoadFloat(dst, *n));
                ctx.set_reg_type(dst, StaticType::Float);
            }
            Literal::Bool(b) => {
                ctx.emit(Instruction::LoadBool(dst, *b));
                ctx.set_reg_type(dst, StaticType::Bool);
            }
            Literal::String(s) => {
                // resolve \x01 sentinel (from \{ escape) to literal {
                let resolved = s.replace('\x01', "{").replace('\x02', "}");
                let idx = self.intern_string(&resolved);
                ctx.emit(Instruction::LoadStr(dst, idx));
                ctx.set_reg_type(dst, StaticType::String);
            }
            Literal::InterpolatedString(s) => {
                // {var} interpolation — use BuildStr; sentinel resolved after interpolation
                if s.contains('{') {
                    return self.compile_interpolated_string(s, lit.span, ctx);
                }
                // No real {var} — just sentinel resolution
                let resolved = s.replace('\x01', "{").replace('\x02', "}");
                let idx = self.intern_string(&resolved);
                ctx.emit(Instruction::LoadStr(dst, idx));
                ctx.set_reg_type(dst, StaticType::String);
            }
            Literal::Char(c) => {
                ctx.emit(Instruction::LoadChar(dst, *c));
                ctx.set_reg_type(dst, StaticType::Char);
            }
        }
        Ok(dst)
    }

    fn compile_binary(
        &mut self,
        bin: &zymbol_ast::BinaryExpr,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        // Short-circuit logical ops
        match bin.op {
            BinaryOp::And => return self.compile_and(bin, ctx),
            BinaryOp::Or => return self.compile_or(bin, ctx),
            _ => {}
        }

        // IMM fast path: right operand is a small integer literal
        // Eliminates a LoadInt + temp register for common patterns like `n - 1`, `n <= 1`
        //
        // Only for the operators it has an instruction for. A juxtaposition is a
        // `Concat` with an Int literal on the right too — `x = n 1` is the text
        // "51" — and it fell into the `unreachable!()` below and panicked (GLB-085).
        let imm_op = matches!(bin.op,
            BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul
            | BinaryOp::Div | BinaryOp::IntDiv | BinaryOp::Mod | BinaryOp::Pow
            | BinaryOp::Eq | BinaryOp::Neq
            | BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge);
        // The left operand, when the fast path compiled it and then gave up on it
        // (a Float or a String). The general path takes it from here instead of
        // compiling it again: twice compiled is twice run, and `(f() + 0.5) + 1`
        // called `f` twice (BUG-VMJS-005).
        let mut left_done: Option<Reg> = None;
        let mark = ctx.live_temps.len();
        if let (true, Expr::Literal(lit)) = (imm_op, bin.right.unwrap_group()) {
            if let Literal::Int(imm) = lit.value {
                if (i32::MIN as i64..=i32::MAX as i64).contains(&imm) {
                    let imm = imm as i32;
                    let mark = ctx.live_temps.len();
                    let r_l = self.compile_expr(&bin.left, ctx)?;
                    let ty_l = ctx.get_reg_type(r_l);
                    if ty_l != StaticType::Float && ty_l != StaticType::String {
                        let dst = match bin.op {
                            BinaryOp::Eq | BinaryOp::Neq => ctx.dst_over(r_l, mark)?,
                            _ => ctx.alloc_temp()?,
                        };
                        let opt_instr: Option<Instruction> = match bin.op {
                            BinaryOp::Add => Some(Instruction::AddIntImm(dst, r_l, imm)),
                            BinaryOp::Sub => Some(Instruction::SubIntImm(dst, r_l, imm)),
                            BinaryOp::Mul => Some(Instruction::MulIntImm(dst, r_l, imm)),
                            BinaryOp::Eq  => { ctx.set_reg_type(dst, StaticType::Bool); Some(Instruction::CmpEqImm(dst, r_l, imm)) }
                            BinaryOp::Neq => { ctx.set_reg_type(dst, StaticType::Bool); Some(Instruction::CmpNeImm(dst, r_l, imm)) }
                            BinaryOp::Lt  => { ctx.set_reg_type(dst, StaticType::Bool); Some(Instruction::CmpLtImm(dst, r_l, imm)) }
                            BinaryOp::Le  => { ctx.set_reg_type(dst, StaticType::Bool); Some(Instruction::CmpLeImm(dst, r_l, imm)) }
                            BinaryOp::Gt  => { ctx.set_reg_type(dst, StaticType::Bool); Some(Instruction::CmpGtImm(dst, r_l, imm)) }
                            BinaryOp::Ge  => { ctx.set_reg_type(dst, StaticType::Bool); Some(Instruction::CmpGeImm(dst, r_l, imm)) }
                            _ => None,
                        };
                        if let Some(instr) = opt_instr {
                            ctx.emit(instr);
                            return Ok(dst);
                        }
                        // Fall through for Div, Mod, Pow etc. — need the r_r register
                        // (we already alloc_temp'd dst, compensate by continuing normally)
                        // Reuse dst as r_r by loading the imm into it, then emit regular op
                        ctx.emit(Instruction::LoadInt(dst, imm as i64));
                        let dst2 = ctx.alloc_temp()?;
                        let instr = match bin.op {
                            BinaryOp::Div => { ctx.set_reg_type(dst2, StaticType::Float); Instruction::DivFloat(dst2, r_l, dst) }
                            BinaryOp::IntDiv => Instruction::DivInt(dst2, r_l, dst),
                            BinaryOp::Mod => Instruction::ModInt(dst2, r_l, dst),
                            BinaryOp::Pow => Instruction::PowInt(dst2, r_l, dst),
                            _ => unreachable!(),
                        };
                        ctx.emit(instr);
                        return Ok(dst2);
                    }
                    left_done = Some(r_l);
                }
            }
        }

        let r_l = match left_done {
            Some(r) => r,
            None => self.compile_expr(&bin.left, ctx)?,
        };
        let r_r = self.compile_expr(&bin.right, ctx)?;

        let ty_l = ctx.get_reg_type(r_l);
        let ty_r = ctx.get_reg_type(r_r);
        let dst = match bin.op {
            // Of two collections the longer may be read no further than its length.
            BinaryOp::Eq | BinaryOp::Neq if r_l != r_r => ctx.dst_over(r_l, mark)?,
            _ => ctx.alloc_temp()?,
        };
        let is_float = ty_l == StaticType::Float || ty_r == StaticType::Float;

        let instr = match bin.op {
            BinaryOp::Concat => {
                // Juxtaposition concatenation — always string concat
                ctx.set_reg_type(dst, StaticType::String);
                Instruction::ConcatStr(dst, r_l, r_r)
            }
            BinaryOp::Add => {
                if is_float {
                    ctx.set_reg_type(dst, StaticType::Float);
                    Instruction::AddFloat(dst, r_l, r_r)
                } else {
                    Instruction::AddInt(dst, r_l, r_r)
                }
            }
            BinaryOp::Sub => if is_float { ctx.set_reg_type(dst, StaticType::Float); Instruction::SubFloat(dst, r_l, r_r) } else { Instruction::SubInt(dst, r_l, r_r) },
            BinaryOp::Mul => if is_float { ctx.set_reg_type(dst, StaticType::Float); Instruction::MulFloat(dst, r_l, r_r) } else { Instruction::MulInt(dst, r_l, r_r) },
            BinaryOp::Div => {
                // ZYVM-001: `/` used to compile to StrSplit when either operand
                // was statically a String or a Char, so `"ab" / "cd"` answered
                // `[ab]` under the VM while the tree-walker refused it with the
                // message that names the operator that DOES split — `$/`. The
                // VM was not skipping a check; it was performing the operation
                // the refusal tells the reader this is not. `$/` still compiles
                // to StrSplit, from its own site.
                ctx.set_reg_type(dst, StaticType::Float);
                Instruction::DivFloat(dst, r_l, r_r)
            }
            BinaryOp::IntDiv => Instruction::DivInt(dst, r_l, r_r),
            BinaryOp::Mod => Instruction::ModInt(dst, r_l, r_r),
            BinaryOp::Pow => if is_float { ctx.set_reg_type(dst, StaticType::Float); Instruction::PowFloat(dst, r_l, r_r) } else { Instruction::PowInt(dst, r_l, r_r) },
            BinaryOp::Eq => Instruction::CmpEq(dst, r_l, r_r),
            BinaryOp::Neq => Instruction::CmpNe(dst, r_l, r_r),
            BinaryOp::Lt => Instruction::CmpLt(dst, r_l, r_r),
            BinaryOp::Le => Instruction::CmpLe(dst, r_l, r_r),
            BinaryOp::Gt => Instruction::CmpGt(dst, r_l, r_r),
            BinaryOp::Ge => Instruction::CmpGe(dst, r_l, r_r),
            BinaryOp::And | BinaryOp::Or => unreachable!(),
            BinaryOp::Pipe => {
                return Err(CompileError::Unsupported("pipe (|>) — VM Fase 4C".into()))
            }
            BinaryOp::Comma => {
                Instruction::ConcatStr(dst, r_l, r_r)
            }
            BinaryOp::Range => {
                return Err(CompileError::Unsupported("range (..) in expression — VM Fase 4C".into()))
            }
        };
        ctx.emit(instr);
        Ok(dst)
    }

    fn compile_and(
        &mut self,
        bin: &zymbol_ast::BinaryExpr,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        let dst = ctx.alloc_temp()?;
        let r_l = self.compile_expr(&bin.left, ctx)?;
        // The left operand is a Bool or the program is refused — checked HERE,
        // before the jump, because the jump answers by truthiness and would
        // otherwise settle `0 && #1` as `#0` (ZYVM-001).
        ctx.emit(Instruction::RequireBool(r_l, true));
        // Short-circuit: if left is false, skip right
        let skip = ctx.emit_jump_if_not_placeholder(r_l);
        let r_r = self.compile_expr(&bin.right, ctx)?;
        ctx.emit(Instruction::And(dst, r_l, r_r));
        // If skipped (short-circuit), dst = false
        let end_jump = ctx.emit_jump_placeholder();
        let false_label = ctx.current_label();
        ctx.patch_jump(skip, false_label);
        ctx.emit(Instruction::LoadBool(dst, false));
        let end_label = ctx.current_label();
        ctx.patch_jump(end_jump, end_label);
        Ok(dst)
    }

    fn compile_or(
        &mut self,
        bin: &zymbol_ast::BinaryExpr,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        let dst = ctx.alloc_temp()?;
        let r_l = self.compile_expr(&bin.left, ctx)?;
        // As in `compile_and`: the guard goes before the jump (ZYVM-001).
        ctx.emit(Instruction::RequireBool(r_l, false));
        // Short-circuit: if left is true, skip right
        let skip = ctx.emit(Instruction::JumpIf(r_l, 0)); // placeholder
        let r_r = self.compile_expr(&bin.right, ctx)?;
        ctx.emit(Instruction::Or(dst, r_l, r_r));
        let end_jump = ctx.emit_jump_placeholder();
        let true_label = ctx.current_label();
        ctx.patch_jump(skip, true_label);
        ctx.emit(Instruction::LoadBool(dst, true));
        let end_label = ctx.current_label();
        ctx.patch_jump(end_jump, end_label);
        Ok(dst)
    }

    fn compile_unary(
        &mut self,
        un: &zymbol_ast::UnaryExpr,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        let r = self.compile_expr(&un.operand, ctx)?;
        let dst = ctx.alloc_temp()?;
        let instr = match un.op {
            UnaryOp::Neg => {
                if ctx.get_reg_type(r) == StaticType::Float {
                    ctx.set_reg_type(dst, StaticType::Float);
                    Instruction::NegFloat(dst, r)
                } else {
                    Instruction::NegInt(dst, r)
                }
            }
            UnaryOp::Not => Instruction::Not(dst, r),
            UnaryOp::Pos => {
                // Asked when it runs: `+"a"` used to come out as `a` (GLB-019 B).
                Instruction::Pos(dst, r)
            }
        };
        ctx.emit(instr);
        Ok(dst)
    }

    /// The expected count when `got` arguments cannot satisfy it, else `None`.
    ///
    /// `None` in, `None` out: a call whose target has no recorded arity — a
    /// closure chunk, a function reached through a path that never registered
    /// one — is compiled as before rather than rejected on a guess. A negative
    /// arity marks a variadic builtin, which any count satisfies.
    fn arity_error(&self, declared: Option<i32>, got: usize) -> Option<i32> {
        match declared {
            Some(expected) if expected >= 0 && expected as usize != got => Some(expected),
            _ => None,
        }
    }

    /// Emit the tree-walker's arity error at this call site.
    ///
    /// This is a backstop, not the primary check. Semantic analysis rejects an
    /// argument-count mismatch before either engine starts, so a program run
    /// through the CLI never reaches these instructions. They matter when the
    /// compiler and VM are driven directly, without that analysis: without them
    /// `Instruction::Call` copies every argument into the callee's register
    /// window and a surplus one overwrites a local, which is silent corruption
    /// rather than an error.
    ///
    /// A `CompileError` would be the wrong shape for a backstop — it would make
    /// the VM refuse programs the tree-walker accepts whenever the two are
    /// driven without analysis. Raising at the call site keeps the engines
    /// interchangeable.
    ///
    /// The two wordings are the tree-walker's, which phrases native and Zymbol
    /// functions differently (`argument(s)` vs `arguments`); parity is measured
    /// on the exact bytes, so they are reproduced rather than unified.
    fn raise_arity(
        &mut self,
        expected: i32,
        got: usize,
        native: bool,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        let msg = if native {
            format!("function expects {} argument(s), got {}", expected, got)
        } else {
            format!("function expects {} arguments, got {}", expected, got)
        };
        let idx = self.intern_string(&msg);
        let dst = ctx.alloc_temp()?;
        ctx.emit(Instruction::RaiseError(idx));
        ctx.emit(Instruction::LoadUnit(dst));
        Ok(dst)
    }

    /// The function `name(…)` calls, when the call can be bound here: one of the
    /// file, or of the enclosing module. A name of the running function hides it
    /// (MEM-2) and is called through its value: `g() { f = x -> x + 1  <~ f(2) }`
    /// called the file's `f` (GLB-192).
    fn called_by_name(&self, name: &str, ctx: &FunctionCtx) -> Option<FuncIdx> {
        if ctx.get_reg(name).is_ok() {
            return None;
        }
        self.function_index.get(name).or_else(|| self.module_scope.get(name)).copied()
    }

    fn compile_call(
        &mut self,
        call: &zymbol_ast::FunctionCallExpr,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        // Check builtin FIRST so stdlib calls (std/math, std/random, i18n re-exports) are
        // handled before the "module does not export function" RaiseError path fires.
        let maybe_builtin_id = match call.callable.unwrap_group() {
            Expr::MemberAccess(ma) => {
                if let Expr::Identifier(obj) = ma.object.unwrap_group() {
                    let qualified = format!("{}::{}", obj.name, ma.field);
                    self.builtin_map.get(&qualified).copied()
                } else { None }
            }
            _ => None,
        };
        if let Some(builtin_id) = maybe_builtin_id {
            let mut arg_regs = Vec::with_capacity(call.arguments.len());
            for arg in &call.arguments {
                arg_regs.push(self.compile_expr(arg, ctx)?);
            }
            // Wrong argument count: raise where the tree-walker raises. Native
            // functions ignore the extra registers, so `math::sqrt(4.0, 9.0)`
            // quietly returned 2 under the VM and errored under the tree-walker.
            if let Some(expected) = self.arity_error(
                self.builtin_arity.get(&builtin_id).copied(),
                call.arguments.len(),
            ) {
                return self.raise_arity(expected, call.arguments.len(), true, ctx);
            }
            let dst = ctx.alloc_temp()?;
            ctx.emit(Instruction::CallBuiltin(dst, builtin_id, arg_regs));
            return Ok(dst);
        }

        // Check if the callable is a known static function name or a module call (alias::func)
        let maybe_func_idx = match call.callable.unwrap_group() {
            Expr::Identifier(id) => self.called_by_name(&id.name, ctx),
            Expr::MemberAccess(ma) if Self::local_hides_alias(ma, ctx) => None,
            Expr::MemberAccess(ma) => {
                if let Expr::Identifier(obj) = ma.object.unwrap_group() {
                    // Module call: obj::func → look up "obj::func" in function_index
                    let qualified = format!("{}::{}", obj.name, ma.field);
                    self.function_index.get(&qualified).copied()
                } else {
                    None
                }
            }
            _ => None,
        };

        // If call target is an unresolved module call (alias::func not exported),
        // emit a RaiseError so the VM produces the correct runtime message.
        if maybe_func_idx.is_none() {
            if let Expr::MemberAccess(ma) = call.callable.unwrap_group() {
                if let Expr::Identifier(obj) = ma.object.unwrap_group() {
                    if self.known_module_aliases.contains(&obj.name) && !Self::local_hides_alias(ma, ctx) {
                        let msg = format!("module '{}' does not export function '{}'", obj.name, ma.field);
                        let idx = self.intern_string(&msg);
                        // Compile arguments for side effects (dropped), then emit RaiseError
                        for arg in &call.arguments {
                            self.compile_expr(arg, ctx)?;
                        }
                        let dst = ctx.alloc_temp()?;
                        ctx.emit(Instruction::RaiseError(idx));
                        ctx.emit(Instruction::LoadUnit(dst));
                        return Ok(dst);
                    }
                }
            }
        }

        // Compile arguments. An output argument is the variable itself — its
        // register is where the write comes back — so it is not pinned, even
        // though every other read of that name in the statement is.
        let mut arg_regs = Vec::with_capacity(call.arguments.len());
        for (i, arg) in call.arguments.iter().enumerate() {
            let unpinned = match arg.unwrap_group() {
                Expr::Identifier(id) if call.out_args.contains(&i) && ctx.pinned.remove(&id.name) => {
                    Some(id.name.clone())
                }
                _ => None,
            };
            let r = self.compile_expr(arg, ctx);
            if let Some(name) = unpinned {
                ctx.pinned.insert(name);
            }
            arg_regs.push(r?);
        }
        let dst = ctx.alloc_temp()?;

        if let Some(func_idx) = maybe_func_idx {
            // Wrong argument count: raise before the call rather than copying the
            // arguments over the callee's registers (see `func_arity`).
            if let Some(expected) = self.arity_error(
                self.func_arity.get(&func_idx).map(|n| *n as i32),
                call.arguments.len(),
            ) {
                return self.raise_arity(expected, call.arguments.len(), false, ctx);
            }
            // Emit SetupOutputWriteback if this function has output params
            if let Some(out_flags) = self.output_param_map.get(&func_idx).cloned() {
                let mut pairs: Vec<(u16, Reg)> = Vec::new();
                for (i, is_out) in out_flags.iter().enumerate() {
                    if *is_out && i < call.arguments.len() {
                        // The arg register IS the caller's variable register (for identifiers)
                        if matches!(call.arguments[i].unwrap_group(), Expr::Identifier(_)) {
                            pairs.push((i as u16, arg_regs[i]));
                        }
                    }
                }
                if !pairs.is_empty() {
                    ctx.emit(Instruction::SetupOutputWriteback(pairs.clone()));
                }
                // An output argument that is module state was loaded into a
                // temporary, and the write came back to that temporary: store
                // it. The VM lost it, where the tree-walker and zyjs kept it
                // (ZYVM-014).
                //
                // And a script's file variable that a function captures is
                // mirrored in a slot, written from `<main>` on every
                // assignment: the write that came back to its register has to
                // reach the slot too. It did not, so a function calling a
                // lambda kept in the variable called the one it was before
                // `swap(f<~)` (BUG-ZYE-011, 2026-12-07) — and the slot kept the
                // old collection alive, so the next edit of what had been
                // inside it copied all of it.
                let in_main = ctx.name == "<main>";
                let to_store: Vec<(u16, Reg)> = pairs.iter().filter_map(|&(i, reg)| {
                    match call.arguments[i as usize].unwrap_group() {
                        Expr::Identifier(id) if ctx.get_reg(&id.name).is_err() => {
                            self.global_var_map.get(&id.name).map(|&g| (g, reg))
                        }
                        Expr::Identifier(id) if in_main => {
                            self.file_var_map.get(&id.name).map(|&g| (g, reg))
                        }
                        _ => None,
                    }
                }).collect();
                ctx.emit(Instruction::Call(dst, func_idx, arg_regs));
                for (g, reg) in to_store {
                    ctx.emit(Instruction::StoreGlobal(g, reg));
                }
                return Ok(dst);
            }
            ctx.emit(Instruction::Call(dst, func_idx, arg_regs));
        } else {
            // Dynamic call: callable is a variable holding a Function value
            let callee_reg = self.compile_expr(call.callable.as_ref(), ctx)?;
            // A callee that is an expression (`v[1](2)`) is refused as the
            // tree-walker refuses it. A NAME gets the check that carries the
            // name, so it can be said: `'v' is not a function` (GLB-034,
            // decided 2026-09-22 — it used to fall through to the VM's generic
            // `this needs Function and got Int`, because the three engines
            // worded the case three ways and there was no decision).
            match call.callable.unwrap_group() {
                Expr::Identifier(id) => {
                    let idx = self.intern_string(&id.name);
                    ctx.emit(Instruction::CallableCheckNamed(callee_reg, idx));
                }
                _ => {
                    ctx.emit(Instruction::CallableCheck(callee_reg, false));
                }
            }
            ctx.emit(Instruction::CallDynamic(dst, callee_reg, arg_regs));
        }
        Ok(dst)
    }

    fn compile_array_literal(
        &mut self,
        arr: &zymbol_ast::ArrayLiteralExpr,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        let dst = ctx.alloc_temp()?;
        ctx.emit(Instruction::NewArray(dst));
        for elem in &arr.elements {
            let r = self.compile_expr(elem, ctx)?;
            ctx.emit(Instruction::ArrayPush(dst, r));
        }
        Ok(dst)
    }

    // ── Module constant evaluation ────────────────────────────────────────────

    /// Try to evaluate a literal expression to a ModuleConst at compile time.
    fn eval_const_expr(expr: &Expr) -> Option<ModuleConst> {
        match expr {
            Expr::Literal(lit) => match &lit.value {
                Literal::Int(n) => Some(ModuleConst::Int(*n)),
                Literal::Float(f) => Some(ModuleConst::Float(*f)),
                Literal::String(s) | Literal::InterpolatedString(s) => Some(ModuleConst::String(s.replace('\x01', "{").replace('\x02', "}"))),
                Literal::Bool(b) => Some(ModuleConst::Bool(*b)),
                Literal::Char(c) => Some(ModuleConst::Char(*c)),
                Literal::Unit => Some(ModuleConst::Unit),
            },
            Expr::Unary(un) if un.op == UnaryOp::Neg => {
                if let Expr::Literal(lit) = un.operand.unwrap_group() {
                    match &lit.value {
                        Literal::Int(n) => Some(ModuleConst::Int(-*n)),
                        Literal::Float(f) => Some(ModuleConst::Float(-f)),
                        _ => None,
                    }
                } else {
                    None
                }
            }
            // A collection literal names a value rather than computing one, so
            // it is a constant by the same reading as `-1` above, and the rule
            // is recursive. `None` if any element is not — one computed element
            // makes the whole thing a computation.
            Expr::Group(g) => Self::eval_const_expr(&g.expr),
            Expr::ArrayLiteral(arr) => arr
                .elements
                .iter()
                .map(Self::eval_const_expr)
                .collect::<Option<Vec<_>>>()
                .map(ModuleConst::Array),
            Expr::Tuple(t) => t
                .elements
                .iter()
                .map(Self::eval_const_expr)
                .collect::<Option<Vec<_>>>()
                .map(ModuleConst::Tuple),
            Expr::NamedTuple(nt) => nt
                .fields
                .iter()
                .map(|(k, v)| Self::eval_const_expr(v).map(|c| (k.clone(), c)))
                .collect::<Option<Vec<_>>>()
                .map(ModuleConst::Dict),
            _ => None,
        }
    }

    /// Emit the instructions that rebuild a module constant in a fresh
    /// register.
    ///
    /// The scalar cases are one `Load*` each, which is what the four call sites
    /// used to write inline. The collections need a sequence — build each
    /// element, then one instruction to gather them — so a shared emitter is
    /// the only way the four sites can stay in agreement.
    fn emit_module_const(
        &mut self,
        mc: &ModuleConst,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        let dst = ctx.alloc_temp()?;
        match mc {
            ModuleConst::Unit => {
                ctx.emit(Instruction::LoadUnit(dst));
            }
            ModuleConst::Int(n) => {
                ctx.emit(Instruction::LoadInt(dst, *n));
            }
            ModuleConst::Float(f) => {
                ctx.set_reg_type(dst, StaticType::Float);
                ctx.emit(Instruction::LoadFloat(dst, *f));
            }
            ModuleConst::String(s) => {
                let idx = self.intern_string(s);
                ctx.set_reg_type(dst, StaticType::String);
                ctx.emit(Instruction::LoadStr(dst, idx));
            }
            ModuleConst::Bool(b) => {
                ctx.set_reg_type(dst, StaticType::Bool);
                ctx.emit(Instruction::LoadBool(dst, *b));
            }
            ModuleConst::Char(c) => {
                ctx.set_reg_type(dst, StaticType::Char);
                ctx.emit(Instruction::LoadChar(dst, *c));
            }
            ModuleConst::Array(items) => {
                ctx.emit(Instruction::NewArray(dst));
                for item in items {
                    let r = self.emit_module_const(item, ctx)?;
                    ctx.emit(Instruction::ArrayPush(dst, r));
                }
            }
            ModuleConst::Tuple(items) => {
                let mut regs = Vec::with_capacity(items.len());
                for item in items {
                    regs.push(self.emit_module_const(item, ctx)?);
                }
                ctx.emit(Instruction::MakeTuple(dst, regs));
            }
            ModuleConst::Dict(fields) => {
                let mut names = Vec::with_capacity(fields.len());
                let mut regs = Vec::with_capacity(fields.len());
                for (k, v) in fields {
                    names.push(self.intern_string(k));
                    regs.push(self.emit_module_const(v, ctx)?);
                }
                ctx.emit(Instruction::MakeNamedTuple(dst, names, regs));
            }
        }
        Ok(dst)
    }

    /// A module constant as a VM startup initializer. Mirrors
    /// [`Self::emit_module_const`] for the globals table, which is built once
    /// rather than compiled into a function body.
    fn global_init_of(mc: &ModuleConst) -> zymbol_bytecode::GlobalInit {
        use zymbol_bytecode::GlobalInit as G;
        match mc {
            ModuleConst::Unit => G::Unit,
            ModuleConst::Int(n) => G::Int(*n),
            ModuleConst::Float(f) => G::Float(*f),
            ModuleConst::Bool(b) => G::Bool(*b),
            ModuleConst::Char(c) => G::Char(*c),
            ModuleConst::String(s) => G::Str(s.clone()),
            ModuleConst::Array(items) => G::Array(items.iter().map(Self::global_init_of).collect()),
            ModuleConst::Tuple(items) => G::Tuple(items.iter().map(Self::global_init_of).collect()),
            ModuleConst::Dict(fields) => G::Dict(
                fields
                    .iter()
                    .map(|(k, v)| (k.clone(), Self::global_init_of(v)))
                    .collect(),
            ),
        }
    }

    // ── String pool ──────────────────────────────────────────────────────────

    fn intern_string(&mut self, s: &str) -> StrIdx {
        if let Some(pos) = self.string_pool.iter().position(|p| p == s) {
            return pos as StrIdx;
        }
        let idx = self.string_pool.len() as StrIdx;
        self.string_pool.push(s.to_string());
        idx
    }

    // ── 4C: Tuples ───────────────────────────────────────────────────────────

    fn compile_tuple(
        &mut self,
        t: &zymbol_ast::TupleExpr,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        let mut regs = Vec::with_capacity(t.elements.len());
        for elem in &t.elements {
            regs.push(self.compile_expr(elem, ctx)?);
        }
        let dst = ctx.alloc_temp()?;
        ctx.emit(Instruction::MakeTuple(dst, regs));
        Ok(dst)
    }

    fn compile_named_tuple(
        &mut self,
        nt: &zymbol_ast::NamedTupleExpr,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        let mut names = Vec::with_capacity(nt.fields.len());
        let mut regs = Vec::with_capacity(nt.fields.len());
        for (name, val_expr) in &nt.fields {
            let name_idx = self.intern_string(name);
            let r = self.compile_expr(val_expr, ctx)?;
            names.push(name_idx);
            regs.push(r);
        }
        let dst = ctx.alloc_temp()?;
        ctx.emit(Instruction::MakeNamedTuple(dst, names, regs));
        Ok(dst)
    }

    // ── 4C: Index + member access ─────────────────────────────────────────────

    fn compile_index(
        &mut self,
        idx: &zymbol_ast::IndexExpr,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        let mark = ctx.live_temps.len();
        let r_arr = self.compile_expr(&idx.array, ctx)?;
        let r_idx = self.compile_expr(&idx.index, ctx)?;
        let dst = ctx.dst_over(r_arr, mark)?;
        ctx.emit(Instruction::ArrayGet(dst, r_arr, r_idx));
        ctx.elem_temps.push(dst);
        Ok(dst)
    }

    /// `m.x` where a variable `m` of a function hides the import alias `m`:
    /// the dot reads the variable (GLB-070, decided 2026-09-26). A function is
    /// its own strong environment, so MEM-7 lets it reuse the name. A variable
    /// of the file lives where the `<#` does, and there the alias keeps the
    /// dot (`corpus/modules_scope/alias_shadowed_by_variable.zy`). `m::f`
    /// names the module whatever the scope holds.
    fn local_hides_alias(ma: &zymbol_ast::MemberAccessExpr, ctx: &FunctionCtx) -> bool {
        !ma.is_module_access
            && ctx.name != "<main>"
            && matches!(ma.object.unwrap_group(), Expr::Identifier(obj) if ctx.get_reg(&obj.name).is_ok())
    }

    fn compile_member_access(
        &mut self,
        ma: &zymbol_ast::MemberAccessExpr,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        // Check if this is a module constant access (alias.CONST_NAME)
        if let Expr::Identifier(obj) = ma.object.unwrap_group() {
            if Self::local_hides_alias(ma, ctx) {
                let r_obj = self.compile_expr(&ma.object, ctx)?;
                let field_idx = self.intern_string(&ma.field);
                let dst = ctx.alloc_temp()?;
                ctx.emit(Instruction::NamedTupleGet(dst, r_obj, field_idx));
                ctx.elem_temps.push(dst);
                return Ok(dst);
            }
            let key = format!("{}.{}", obj.name, ma.field);
            if let Some(mc) = self.module_constants.get(&key).cloned() {
                return self.emit_module_const(&mc, ctx);
            }
            // A known alias with an unknown field is not an unknown variable.
            // Falling through compiled `E` as an expression and reported
            // `undefined variable 'E'`, which sends the reader to look for a
            // definition that is right there. The tree-walker's wording, since
            // it names the module and lists what it does have.
            if self.known_module_aliases.contains(&obj.name) {
                let mut available: Vec<&str> = self.module_constants.keys()
                    .filter_map(|k| k.strip_prefix(&format!("{}.", obj.name)))
                    .collect();
                available.sort_unstable();
                let shown = if available.is_empty() {
                    "none".to_string()
                } else {
                    available.join(", ")
                };
                return Err(CompileError::ModuleHasNoConstant(
                    obj.name.clone(), ma.field.clone(), shown));
            }
        }
        let mark = ctx.live_temps.len();
        let r_obj = self.compile_expr(&ma.object, ctx)?;
        let field_idx = self.intern_string(&ma.field);
        let dst = ctx.dst_over(r_obj, mark)?;
        ctx.emit(Instruction::NamedTupleGet(dst, r_obj, field_idx));
        ctx.elem_temps.push(dst);
        Ok(dst)
    }

    // ── 4C: Match ────────────────────────────────────────────────────────────

    fn compile_match_expr(
        &mut self,
        m: &zymbol_ast::MatchExpr,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        // The statement that holds this `??`: the arms' own statements stamp
        // their lines as they compile, and the error for a value no arm matches
        // is emitted after them (ZYVM-011).
        let at = ctx.cur_src;
        let r_sub = self.compile_expr(&m.scrutinee, ctx)?;
        let dst = ctx.alloc_temp()?;
        ctx.emit(Instruction::LoadUnit(dst)); // default result

        let mut end_patches: Vec<usize> = Vec::new();
        let mut has_wildcard = false;

        for case in &m.cases {
            if matches!(case.pattern, Pattern::Wildcard(_)) {
                has_wildcard = true;
                // Wildcard matches everything: compile body, store to dst, jump to end
                // The value first, then the arm's block: `p => v { … }` gives
                // `v` and runs the block, as the tree-walker does. The `else`
                // here dropped the block whenever there was a value (ZYVM-009).
                let scope = ctx.save_scope();
                if let Some(val) = &case.value {
                    let r = self.compile_expr(val, ctx)?;
                    ctx.emit(Instruction::CopyReg(dst, r));
                }
                if let Some(block) = &case.block {
                    self.compile_block(block, ctx)?;
                }
                ctx.leave_scope(scope);
                let j = ctx.emit_jump_placeholder();
                end_patches.push(j);
                break; // Wildcard is always last
            }

            let (skip_patches, to_body_patches) =
                self.emit_pattern_test(&case.pattern, r_sub, ctx)?;

            // Body starts here — both the fall-through and the explicit
            // "matched" jumps land on this label
            let body_label = ctx.current_label();
            for p in to_body_patches {
                ctx.patch_jump(p, body_label);
            }

            let scope = ctx.save_scope();
            // `##Kind(m) =>`: the message goes into `m` as `m = …` would — the
            // register of a visible `m` (no shadowing, MEM-7), a new one
            // otherwise. The analyser keeps a new `m` from being read after
            // the arm.
            if let Some(name) = case.pattern.bound_name() {
                let r_msg = ctx.alloc_temp()?;
                ctx.emit(Instruction::ErrorMessage(r_msg, r_sub));
                ctx.set_reg_type(r_msg, StaticType::String);
                self.store_to_name(name, r_msg, ctx)?;
                ctx.wrote(name);
            }

            if let Some(val) = &case.value {
                let r = self.compile_expr(val, ctx)?;
                ctx.emit(Instruction::CopyReg(dst, r));
            }
            if let Some(block) = &case.block {
                self.compile_block(block, ctx)?;
            }
            ctx.leave_scope(scope);

            let j = ctx.emit_jump_placeholder();
            end_patches.push(j);

            let next_case = ctx.current_label();
            for p in skip_patches {
                ctx.patch_jump(p, next_case);
            }
        }

        // Falling past the last case means no arm matched. That aborts, as in
        // the tree-walker: a `##_` nobody computed must not flow on (GLB-016).
        // At the line of the statement, as every runtime error is: stamped
        // with the last statement of an arm, `?? v { 1 => { >> "uno" ¶ } }`
        // failed at the `>>` (ZYVM-011). And so is what follows the `??` in
        // the same statement — `x = 1 + (?? v { 1 => "uno" { >> "a" ¶ } })`
        // failed at the `>>` too (GLB-106).
        ctx.cur_src = at;
        if !has_wildcard {
            let idx = self.intern_string("no pattern matched in match expression");
            ctx.emit(Instruction::RaiseError(idx));
        }

        let end_label = ctx.current_label();
        for pos in end_patches {
            ctx.patch_jump(pos, end_label);
        }
        Ok(dst)
    }

    /// Emit the runtime test for a single match pattern against `r_sub`.
    ///
    /// Contract: falling through past the emitted code means the pattern
    /// matched, so the arm body must follow immediately. The two returned
    /// placeholder lists are `(skips, to_body)`: `skips` must be patched to
    /// the next case, `to_body` to the label where the arm body starts.
    fn emit_pattern_test(
        &mut self,
        pattern: &Pattern,
        r_sub: Reg,
        ctx: &mut FunctionCtx,
    ) -> Result<(Vec<usize>, Vec<usize>), CompileError> {
        let mut skips: Vec<usize> = Vec::new();
        let mut to_body: Vec<usize> = Vec::new();

        match pattern {
            Pattern::Wildcard(_) => {
                // Always matches: nothing to emit, fall through to the body
            }
            // `##Kind(…)`: an error of this kind. The binding, if any, is made
            // by the arm (`compile_match_expr`), after the test has passed.
            Pattern::ErrorKind(kind, _, _) => {
                let idx = self.intern_string(kind);
                let r_is = ctx.alloc_temp()?;
                ctx.emit(Instruction::ErrorKindIs(r_is, r_sub, idx));
                skips.push(ctx.emit_jump_if_not_placeholder(r_is));
            }
            Pattern::Or(alternatives, _) => {
                // Test alternatives left to right; the first match jumps to the body
                for (i, alt) in alternatives.iter().enumerate() {
                    let (alt_skips, alt_to_body) = self.emit_pattern_test(alt, r_sub, ctx)?;
                    to_body.extend(alt_to_body);

                    if i + 1 < alternatives.len() {
                        // Falling through means this alternative matched
                        to_body.push(ctx.emit_jump_placeholder());
                        let next_alt = ctx.current_label();
                        for s in alt_skips {
                            ctx.patch_jump(s, next_alt);
                        }
                    } else {
                        // Last alternative: its failure skips the whole arm
                        skips.extend(alt_skips);
                    }
                }
            }
            Pattern::Literal(lit, _) => {
                    let skip_patch = match lit {
                        zymbol_common::Literal::Int(n) => {
                            let r_cmp = ctx.alloc_temp()?;
                            self.emit_int_eq(ctx, r_cmp, r_sub, *n)?;
                            ctx.emit_jump_if_not_placeholder(r_cmp)
                        }
                        zymbol_common::Literal::Float(f) => {
                            let r_f = ctx.alloc_temp()?;
                            ctx.emit(Instruction::LoadFloat(r_f, *f));
                            let r_eq = ctx.alloc_temp()?;
                            ctx.emit(Instruction::CmpEq(r_eq, r_sub, r_f));
                            ctx.emit_jump_if_not_placeholder(r_eq)
                        }
                        zymbol_common::Literal::String(s) | zymbol_common::Literal::InterpolatedString(s) => {
                            let resolved = s.replace('\x01', "{").replace('\x02', "}");
                            let idx = self.intern_string(&resolved);
                            let body_label = ctx.current_label() + 2; // skip to MatchStr body
                            let _ms_pos = ctx.emit(Instruction::MatchStr(r_sub, idx, body_label as Label));
                            ctx.emit_jump_placeholder() // will patch to skip
                        }
                        zymbol_common::Literal::Bool(b) => {
                            let r_cmp = ctx.alloc_temp()?;
                            ctx.emit(Instruction::LoadBool(r_cmp, *b));
                            let r_eq = ctx.alloc_temp()?;
                            ctx.emit(Instruction::CmpEq(r_eq, r_sub, r_cmp));
                            ctx.emit_jump_if_not_placeholder(r_eq)
                        }
                        zymbol_common::Literal::Char(c) => {
                            let r_c = ctx.alloc_temp()?;
                            ctx.emit(Instruction::LoadChar(r_c, *c));
                            let r_eq = ctx.alloc_temp()?;
                            ctx.emit(Instruction::CmpEq(r_eq, r_sub, r_c));
                            ctx.emit_jump_if_not_placeholder(r_eq)
                        }
                        _ => ctx.emit_jump_placeholder(), // unsupported, always skip
                    };
                    skips.push(skip_patch);
                }
                Pattern::Range(start, end_expr, _) => {
                    // A Char range, `'a'..'m'`: the tree-walker's other kind of
                    // range. This arm refused to compile it as "non-int", so a
                    // program both other engines ran did not start (ZYVM-032).
                    if let (Expr::Literal(l1), Expr::Literal(l2)) = (start.unwrap_group(), end_expr.unwrap_group()) {
                        if let (Literal::Char(lo), Literal::Char(hi)) = (&l1.value, &l2.value) {
                            let body_label = (ctx.current_label() + 2) as Label;
                            ctx.emit(Instruction::MatchCharRange(r_sub, *lo, *hi, body_label));
                            skips.push(ctx.emit_jump_placeholder());
                            return Ok((skips, to_body));
                        }
                    }
                    // Range pattern: lo..hi
                    let lo = if let Expr::Literal(l) = start.unwrap_group() {
                        if let Literal::Int(n) = l.value { n }
                        else { return Err(CompileError::Unsupported("non-int range in match".into())); }
                    } else { return Err(CompileError::Unsupported("dynamic range in match".into())); };
                    let hi = if let Expr::Literal(l) = end_expr.unwrap_group() {
                        if let Literal::Int(n) = l.value { n }
                        else { return Err(CompileError::Unsupported("non-int range in match".into())); }
                    } else { return Err(CompileError::Unsupported("dynamic range in match".into())); };

                    let body_label = (ctx.current_label() + 2) as Label;
                    ctx.emit(Instruction::MatchRange(r_sub, lo, hi, body_label));
                    skips.push(ctx.emit_jump_placeholder());
                }
                Pattern::Comparison(op, expr, _) => {
                    // Comparison pattern: implicit scrutinee op rhs
                    let r_rhs = self.compile_expr(expr, ctx)?;
                    let r_cmp = ctx.alloc_temp()?;
                    let instr = match op {
                        BinaryOp::Lt  => Instruction::CmpLt(r_cmp, r_sub, r_rhs),
                        BinaryOp::Gt  => Instruction::CmpGt(r_cmp, r_sub, r_rhs),
                        BinaryOp::Le  => Instruction::CmpLe(r_cmp, r_sub, r_rhs),
                        BinaryOp::Ge  => Instruction::CmpGe(r_cmp, r_sub, r_rhs),
                        BinaryOp::Eq  => Instruction::CmpEq(r_cmp, r_sub, r_rhs),
                        BinaryOp::Neq => Instruction::CmpNe(r_cmp, r_sub, r_rhs),
                        _ => return Err(CompileError::Unsupported(
                            format!("unsupported op {:?} in comparison pattern", op)
                        )),
                    };
                    ctx.emit(instr);
                    skips.push(ctx.emit_jump_if_not_placeholder(r_cmp));
                }
                Pattern::Ident(name, span) => {
                    let r_cmp = self.compile_ident_pattern_test(name, *span, r_sub, ctx)?;
                    skips.push(ctx.emit_jump_if_not_placeholder(r_cmp));
                }
                Pattern::List(patterns, _) => {
                    // Runtime dual dispatch: structural for array scrutinee, containment for scalar
                    let r_is_arr = ctx.alloc_temp()?;
                    ctx.emit(Instruction::IsArray(r_is_arr, r_sub));
                    let patch_to_contain = ctx.emit_jump_if_not_placeholder(r_is_arr);

                    // === Structural path (scrutinee is array) ===
                    let mut struct_skip_patches: Vec<usize> = Vec::new();
                    let r_len = ctx.alloc_temp()?;
                    ctx.emit(Instruction::ArrayLen(r_len, r_sub));
                    let r_ok = ctx.alloc_temp()?;
                    ctx.emit(Instruction::CmpEqImm(r_ok, r_len, patterns.len() as i32));
                    struct_skip_patches.push(ctx.emit_jump_if_not_placeholder(r_ok));

                    for (i, sub_pat) in patterns.iter().enumerate() {
                        match sub_pat {
                            Pattern::Wildcard(_) => {}
                            Pattern::Literal(lit, _) => {
                                let r_idx = ctx.alloc_temp()?;
                                ctx.emit(Instruction::LoadInt(r_idx, (i + 1) as i64));
                                let r_elem = ctx.alloc_temp()?;
                                ctx.emit(Instruction::ArrayGet(r_elem, r_sub, r_idx));
                                match lit {
                                    zymbol_common::Literal::Int(n) => {
                                        let r_cmp = ctx.alloc_temp()?;
                                        self.emit_int_eq(ctx, r_cmp, r_elem, *n)?;
                                        struct_skip_patches.push(ctx.emit_jump_if_not_placeholder(r_cmp));
                                    }
                                    // It fell to `_ => {}` below: a decimal element
                                    // was not compared, so it matched anything.
                                    zymbol_common::Literal::Float(f) => {
                                        let r_f = ctx.alloc_temp()?;
                                        ctx.emit(Instruction::LoadFloat(r_f, *f));
                                        let r_cmp = ctx.alloc_temp()?;
                                        ctx.emit(Instruction::CmpEq(r_cmp, r_elem, r_f));
                                        struct_skip_patches.push(ctx.emit_jump_if_not_placeholder(r_cmp));
                                    }
                                    zymbol_common::Literal::String(s) | zymbol_common::Literal::InterpolatedString(s) => {
                                        let resolved = s.replace('\x01', "{").replace('\x02', "}");
                                        let idx = self.intern_string(&resolved);
                                        let body_lbl = (ctx.current_label() + 2) as Label;
                                        ctx.emit(Instruction::MatchStr(r_elem, idx, body_lbl));
                                        struct_skip_patches.push(ctx.emit_jump_placeholder());
                                    }
                                    zymbol_common::Literal::Bool(b) => {
                                        let r_b = ctx.alloc_temp()?;
                                        ctx.emit(Instruction::LoadBool(r_b, *b));
                                        let r_cmp = ctx.alloc_temp()?;
                                        ctx.emit(Instruction::CmpEq(r_cmp, r_elem, r_b));
                                        struct_skip_patches.push(ctx.emit_jump_if_not_placeholder(r_cmp));
                                    }
                                    zymbol_common::Literal::Char(c) => {
                                        let r_c = ctx.alloc_temp()?;
                                        ctx.emit(Instruction::LoadChar(r_c, *c));
                                        let r_cmp = ctx.alloc_temp()?;
                                        ctx.emit(Instruction::CmpEq(r_cmp, r_elem, r_c));
                                        struct_skip_patches.push(ctx.emit_jump_if_not_placeholder(r_cmp));
                                    }
                                    _ => {}
                                }
                            }
                            // An identifier is a value to compare, and the whole
                            // point of DM-26 is that it used to fall through the
                            // catch-all below and match silently.
                            Pattern::Ident(name, span) => {
                                let r_idx = ctx.alloc_temp()?;
                                ctx.emit(Instruction::LoadInt(r_idx, (i + 1) as i64));
                                let r_elem = ctx.alloc_temp()?;
                                ctx.emit(Instruction::ArrayGet(r_elem, r_sub, r_idx));
                                match self.compile_ident_pattern_test(name, *span, r_elem, ctx) {
                                    Ok(r_cmp) => {
                                        struct_skip_patches
                                            .push(ctx.emit_jump_if_not_placeholder(r_cmp));
                                    }
                                    // An undefined name has to fail *when the arm
                                    // is reached*, not when the file is compiled.
                                    // The arity check above already jumped out on
                                    // a length mismatch, so the tree-walker never
                                    // looks at `a` in `?? [1,2] { [a,b,c] => … }`
                                    // and answers `_`. Raising here at compile
                                    // time would refuse a program it runs.
                                    Err(CompileError::UndefinedVariable(n)) => {
                                        let idx = self.intern_string(&format!(
                                            "undefined variable '{}' in match pattern", n));
                                        ctx.emit(Instruction::RaiseError(idx));
                                    }
                                    Err(e) => return Err(e),
                                }
                            }
                            // A range, a comparison or a list inside the list is
                            // tested on its element as the same pattern is in an
                            // arm, as the tree-walker does (GLB-148). They fell to
                            // an empty arm here and passed, so `[9]` matched
                            // `[1..5]` and `[[9, 2]]` matched `[[1, _]]`.
                            other => {
                                let r_idx = ctx.alloc_temp()?;
                                ctx.emit(Instruction::LoadInt(r_idx, (i + 1) as i64));
                                let r_elem = ctx.alloc_temp()?;
                                ctx.emit(Instruction::ArrayGet(r_elem, r_sub, r_idx));
                                let (sub_skips, sub_to_body) = self.emit_pattern_test(other, r_elem, ctx)?;
                                struct_skip_patches.extend(sub_skips);
                                let next_elem = ctx.current_label();
                                for p in sub_to_body {
                                    ctx.patch_jump(p, next_elem);
                                }
                            }
                        }
                    }
                    // Structural matched — jump to body (placeholder, patched after body label)
                    let patch_struct_to_body = ctx.emit_jump_placeholder();

                    // === Containment path (scrutinee is scalar) ===
                    let containment_label = ctx.current_label();
                    ctx.patch_jump(patch_to_contain, containment_label);

                    let mut jump_to_body_patches: Vec<usize> = Vec::new();
                    for sub_pat in patterns.iter() {
                        match sub_pat {
                            Pattern::Wildcard(_) => {
                                // Wildcard in containment: always matches
                                jump_to_body_patches.push(ctx.emit_jump_placeholder());
                            }
                            Pattern::Literal(lit, _) => {
                                let r_cmp = ctx.alloc_temp()?;
                                match lit {
                                    zymbol_common::Literal::Int(n) => {
                                        self.emit_int_eq(ctx, r_cmp, r_sub, *n)?;
                                        jump_to_body_patches.push(ctx.emit(Instruction::JumpIf(r_cmp, 0)));
                                    }
                                    zymbol_common::Literal::Float(f) => {
                                        let r_f = ctx.alloc_temp()?;
                                        ctx.emit(Instruction::LoadFloat(r_f, *f));
                                        ctx.emit(Instruction::CmpEq(r_cmp, r_sub, r_f));
                                        jump_to_body_patches.push(ctx.emit(Instruction::JumpIf(r_cmp, 0)));
                                    }
                                    zymbol_common::Literal::String(s) | zymbol_common::Literal::InterpolatedString(s) => {
                                        let resolved = s.replace('\x01', "{").replace('\x02', "}");
                                        let idx = self.intern_string(&resolved);
                                        jump_to_body_patches.push(ctx.emit(Instruction::MatchStr(r_sub, idx, 0)));
                                    }
                                    zymbol_common::Literal::Bool(b) => {
                                        let r_b = ctx.alloc_temp()?;
                                        ctx.emit(Instruction::LoadBool(r_b, *b));
                                        ctx.emit(Instruction::CmpEq(r_cmp, r_sub, r_b));
                                        jump_to_body_patches.push(ctx.emit(Instruction::JumpIf(r_cmp, 0)));
                                    }
                                    zymbol_common::Literal::Char(c) => {
                                        let r_c = ctx.alloc_temp()?;
                                        ctx.emit(Instruction::LoadChar(r_c, *c));
                                        ctx.emit(Instruction::CmpEq(r_cmp, r_sub, r_c));
                                        jump_to_body_patches.push(ctx.emit(Instruction::JumpIf(r_cmp, 0)));
                                    }
                                    _ => {}
                                }
                            }
                            // A name is its value, compared (DM-26), as in the
                            // structural path: here it never matched, so
                            // `?? 3 { [a] => … }` with `a = 3` took the `_`.
                            Pattern::Ident(name, span) => {
                                match self.compile_ident_pattern_test(name, *span, r_sub, ctx) {
                                    Ok(r_cmp) => {
                                        jump_to_body_patches.push(ctx.emit(Instruction::JumpIf(r_cmp, 0)));
                                    }
                                    Err(CompileError::UndefinedVariable(n)) => {
                                        let idx = self.intern_string(&format!(
                                            "undefined variable '{}' in match pattern", n));
                                        ctx.emit(Instruction::RaiseError(idx));
                                    }
                                    Err(e) => return Err(e),
                                }
                            }
                            // A range, a comparison or a nested list: the scalar is
                            // tested as the same pattern tests it in an arm
                            // (GLB-148). They never matched here.
                            other => {
                                let (sub_skips, sub_to_body) = self.emit_pattern_test(other, r_sub, ctx)?;
                                jump_to_body_patches.extend(sub_to_body);
                                jump_to_body_patches.push(ctx.emit_jump_placeholder());
                                let next_elem = ctx.current_label();
                                for p in sub_skips {
                                    ctx.patch_jump(p, next_elem);
                                }
                            }
                        }
                    }
                    // No containment match → skip to next case
                    let patch_contain_no_match = ctx.emit_jump_placeholder();

                    // Both paths reach the body through explicit jumps
                    to_body.push(patch_struct_to_body);
                    to_body.extend(jump_to_body_patches);
                    skips.extend(struct_skip_patches);
                    skips.push(patch_contain_no_match);
                }
            }

        Ok((skips, to_body))
    }

    // ── 4C: Statement::Match ─────────────────────────────────────────────────

    fn compile_match_stmt(
        &mut self,
        m: &zymbol_ast::MatchExpr,
        ctx: &mut FunctionCtx,
    ) -> Result<(), CompileError> {
        // Same as match expr but result is discarded (or stored in a named variable)
        // The MatchExpr can be used as both statement and expression
        self.compile_match_expr(m, ctx)?;
        Ok(())
    }

    // ── 4C: Collection ops ───────────────────────────────────────────────────

    fn compile_collection_length(
        &mut self,
        cl: &zymbol_ast::CollectionLengthExpr,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        // Fusion: (s $/ sep)$#  →  StrSplitCount  (zero Vec<Value>, via intrinsics)
        if let zymbol_ast::Expr::StringSplit(split) = cl.collection.as_ref() {
            let r_str = self.compile_expr(&split.string, ctx)?;
            let r_sep = self.compile_expr(&split.delimiter, ctx)?;
            let dst   = ctx.alloc_temp()?;
            ctx.emit(Instruction::StrSplitCount(dst, r_str, r_sep));
            ctx.set_reg_type(dst, StaticType::Int);
            return Ok(dst);
        }
        let mark = ctx.live_temps.len();
        let r = self.compile_expr(&cl.collection, ctx)?;
        let ty = ctx.get_reg_type(r);
        let dst = ctx.dst_over(r, mark)?;
        if ty == StaticType::String {
            ctx.emit(Instruction::StrLen(dst, r));
        } else {
            ctx.emit(Instruction::ArrayLen(dst, r));
        }
        ctx.set_reg_type(dst, StaticType::Int);
        Ok(dst)
    }

    fn compile_collection_append(
        &mut self,
        ca: &zymbol_ast::CollectionAppendExpr,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        let r_coll = self.compile_expr(&ca.collection, ctx)?;
        let r_elem = self.compile_expr(&ca.element, ctx)?;
        // Copy collection first (non-destructive semantics), then push
        let dst = ctx.alloc_temp()?;
        ctx.emit(Instruction::CopyReg(dst, r_coll));
        ctx.emit(Instruction::ArrayPush(dst, r_elem));
        Ok(dst)
    }

    fn compile_collection_remove(
        &mut self,
        cr: &zymbol_ast::CollectionRemoveAtExpr,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        let r_coll = self.compile_expr(&cr.collection, ctx)?;
        let r_idx = self.compile_expr(&cr.index, ctx)?;
        let dst = ctx.alloc_temp()?;
        ctx.emit(Instruction::CopyReg(dst, r_coll));
        ctx.emit(Instruction::ArrayRemove(dst, r_idx));
        Ok(dst)
    }

    fn compile_collection_contains(
        &mut self,
        cc: &zymbol_ast::CollectionContainsExpr,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        let mark = ctx.live_temps.len();
        let r_coll = self.compile_expr(&cc.collection, ctx)?;
        let r_elem = self.compile_expr(&cc.element, ctx)?;
        let ty_coll = ctx.get_reg_type(r_coll);
        let dst = ctx.dst_over(r_coll, mark)?;
        if ty_coll == StaticType::String {
            ctx.emit(Instruction::StrContains(dst, r_coll, r_elem));
        } else {
            ctx.emit(Instruction::ArrayContains(dst, r_coll, r_elem));
        }
        ctx.set_reg_type(dst, StaticType::Bool);
        Ok(dst)
    }

    /// Compile the test an `Ident` pattern performs against `r_sub`, leaving the
    /// boolean result in the returned register.
    ///
    /// An identifier in a pattern is a **value that gets compared**, never a name
    /// that gets bound — `?? codigo { umbral => … }` compares `codigo` against
    /// the value of `umbral` (`corpus/match/13_ident_scalar.zy`), and an
    /// identifier naming nothing is an error, which is what
    /// `CompileError::UndefinedVariable` below is for.
    ///
    /// Extracted so the list pattern can run the same test on each element. It
    /// could not before: the structural path handled only `Wildcard` and
    /// `Literal` and let everything else fall through a catch-all that emitted
    /// nothing, so `?? [9,8,7] { [a, b, c] => … }` **took the branch** with `a`,
    /// `b` and `c` undefined, while the tree-walker refused it. A pattern that
    /// matches when it should raise is the worst way to be wrong, and this is
    /// the engine that is going to be the default (DM-26).
    fn compile_ident_pattern_test(
        &mut self,
        name: &str,
        span: zymbol_span::Span,
        r_sub: Reg,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        // Load the variable; if array → containment, else → equality
        let r_var = if let Ok(r) = ctx.get_reg(name) {
            self.check_born(name, ctx);
            r
        } else if let Some(mc) = self.global_consts.get(name).cloned() {
            self.emit_module_const(&mc, ctx)?
        } else if let Some(&gvar_idx) = self.global_var_map.get(name) {
            let r = ctx.alloc_temp()?;
            ctx.emit(Instruction::LoadGlobal(r, gvar_idx));
            r
        } else {
            // Whatever else the name is as an EXPRESSION, it is here too
            // (GLB-125). A named function is a value everywhere — `h = f`,
            // `h == f` — and `?? h { f => … }` asks whether `h` is that
            // function; this table of three places did not hold functions, so
            // the pattern was `undefined variable 'f'` for a name in plain view.
            self.compile_expr(
                &Expr::Identifier(zymbol_ast::IdentifierExpr::new(name.to_string(), span)),
                ctx,
            ).map_err(|_| CompileError::UndefinedVariable(name.to_string()))?
        };
        // Runtime dispatch: array variable → containment check, scalar → equality
        let r_is_arr = ctx.alloc_temp()?;
        ctx.emit(Instruction::IsArray(r_is_arr, r_var));
        let patch_to_eq = ctx.emit_jump_if_not_placeholder(r_is_arr);
        // Array branch: ArrayContains(r_cmp, r_var, r_sub)
        let r_cmp = ctx.alloc_temp()?;
        ctx.emit(Instruction::ArrayContains(r_cmp, r_var, r_sub));
        let patch_arr_skip = ctx.emit_jump_placeholder(); // jump over eq branch
        // Scalar branch:
        let eq_label = ctx.current_label();
        ctx.patch_jump(patch_to_eq, eq_label);
        ctx.emit(Instruction::CmpEq(r_cmp, r_sub, r_var));
        // Merge point:
        let merge_label = ctx.current_label();
        ctx.patch_jump(patch_arr_skip, merge_label);
        Ok(r_cmp)
    }

    /// The operands appended to a text by `s = s x y`, every one of them
    /// evaluated before the first append writes `recv`: left to right, `y` sees
    /// the `s` the statement started with. An operand that IS the receiver's
    /// register is copied out first, or `s = s "-" s` would append the text it
    /// had already grown.
    fn compile_concat_parts(
        &mut self,
        parts: &[&Expr],
        recv: Reg,
        ctx: &mut FunctionCtx,
    ) -> Result<Vec<Reg>, CompileError> {
        let mut regs = Vec::with_capacity(parts.len());
        for part in parts {
            let r = self.compile_expr(part, ctx)?;
            if r == recv {
                let t = ctx.alloc_temp()?;
                ctx.emit(Instruction::CopyReg(t, recv));
                regs.push(t);
            } else {
                regs.push(r);
            }
        }
        Ok(regs)
    }

    /// Clear the temporaries this statement loaded module state `g` into, except
    /// the ones the edit about to run reads. See `FunctionCtx::state_temps`.
    fn release_state_temps(g: u16, keep: &[Reg], ctx: &mut FunctionCtx) {
        let stale: Vec<Reg> = ctx.state_temps.iter()
            .filter(|&&(slot, reg)| slot == g && !keep.contains(&reg))
            .map(|&(_, reg)| reg)
            .collect();
        for reg in stale {
            ctx.emit(Instruction::LoadUnit(reg));
        }
    }

    fn compile_collection_update(
        &mut self,
        cu: &zymbol_ast::CollectionUpdateExpr,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        // A bare `$~` expression is the functional update: it derives a new
        // collection and a tuple is a legal target.
        self.compile_collection_update_as(cu, None, Receiver::Copy, ctx)
    }

    /// The value `X[p]$~ value` writes, and the edit left to run on it.
    ///
    /// `d.a$+ v`, `m[1]$++ x y`, `d.t$~ (d.t "x")`: the value edits an element
    /// of a collection. Computed whole and then written, it cost the element's
    /// size every time — the place and the register were two owners — which is
    /// a list kept in a record, the shape of most programs' state (ZYVM-036).
    /// So the element is read and its operands computed, in their order, and
    /// the edit itself is handed back: it runs once the place has let go of the
    /// element (`DetachAt`), right before the write. Nothing here has to know
    /// that the element edited is the one written: `DetachAt` looks.
    fn compile_element_value(
        &mut self,
        value: &Expr,
        receiver: Receiver,
        ctx: &mut FunctionCtx,
    ) -> Result<(Reg, ElementEdit), CompileError> {
        let inside = |e: &Expr| match e.unwrap_group() {
            Expr::Index(_) => true,
            Expr::DeepIndex(di) => di.path.steps.iter().all(|s| s.range_end.is_none()),
            Expr::MemberAccess(ma) => !ma.is_module_access,
            _ => false,
        };
        let mut edit = ElementEdit::default();
        let value = value.unwrap_group();
        if matches!(receiver, Receiver::Copy) {
            return Ok((self.compile_expr(value, ctx)?, edit));
        }
        let elem = match value {
            // One append or a chain of them, checked as they are at the top
            // level: `m[1]$~ (m[1]$+ a$+ b)` copied `m[1]` (ZYVM-040).
            Expr::CollectionAppend(_) if inside(append_chain(value).0) => {
                let (root, elements) = append_chain(value);
                let elem = self.compile_element(root, ctx)?;
                for element in &elements {
                    let r = self.compile_expr(element, ctx)?;
                    if elements.len() > 1 {
                        ctx.emit(Instruction::AssertAppend(elem, r));
                    }
                    edit.operands.push(r);
                    edit.steps.push(Instruction::ArrayPush(elem, r));
                }
                elem
            }
            Expr::ConcatBuild(cb) if inside(&cb.base) => {
                let elem = self.compile_element(&cb.base, ctx)?;
                for item in &cb.items {
                    edit.operands.push(self.compile_expr(item, ctx)?);
                }
                edit.steps.push(Instruction::ConcatBuild(elem, elem, edit.operands.clone()));
                elem
            }
            Expr::CollectionRemoveAt(ra) if inside(&ra.collection) => {
                let elem = self.compile_element(&ra.collection, ctx)?;
                let r = self.compile_expr(&ra.index, ctx)?;
                edit.operands.push(r);
                edit.steps.push(Instruction::ArrayRemove(elem, r));
                elem
            }
            Expr::CollectionInsert(ci) if inside(&ci.collection) => {
                let elem = self.compile_element(&ci.collection, ctx)?;
                let r_idx = self.compile_expr(&ci.index, ctx)?;
                let r = self.compile_expr(&ci.element, ctx)?;
                edit.operands.extend([r_idx, r]);
                edit.steps.push(Instruction::ArrayInsert(elem, r_idx, r));
                elem
            }
            Expr::CollectionRemoveRange(cr) if inside(&cr.collection) => {
                let elem = self.compile_element(&cr.collection, ctx)?;
                let r_lo = self.compile_remove_range_bounds(cr, ctx)?;
                edit.operands.extend([r_lo, r_lo + 1]);
                edit.steps.push(Self::remove_range_instruction(cr, elem, r_lo));
                elem
            }
            Expr::Binary(bin) if bin.op == BinaryOp::Concat => {
                let (root, parts) = concat_chain(value);
                if !inside(root) {
                    return Ok((self.compile_expr(value, ctx)?, edit));
                }
                let elem = self.compile_element(root, ctx)?;
                edit.operands = self.compile_concat_parts(&parts, elem, ctx)?;
                edit.steps.extend(edit.operands.iter().map(|&r| Instruction::ConcatStr(elem, elem, r)));
                elem
            }
            _ => return Ok((self.compile_expr(value, ctx)?, edit)),
        };
        Ok((elem, edit))
    }

    /// An element of a collection, in a register that is no name's.
    fn compile_element(&mut self, e: &Expr, ctx: &mut FunctionCtx) -> Result<Reg, CompileError> {
        let r = self.compile_expr(e, ctx)?;
        if !ctx.register_map.values().any(|&named| named == r) {
            return Ok(r);
        }
        let t = ctx.alloc_temp()?;
        ctx.emit(Instruction::CopyReg(t, r));
        Ok(t)
    }

    /// `compile_collection_update`, told whether the source form was the
    /// in-place `t[i] = val` (`in_place`) or the functional `t[i]$~ val`.
    /// The only thing it changes is which opcode carries the write, and the
    /// only thing that distinguishes them is whether a positional tuple at the
    /// root is refused.
    fn compile_collection_update_as(
        &mut self,
        cu: &zymbol_ast::CollectionUpdateExpr,
        in_place: Option<&str>,
        receiver: Receiver,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        // Where the write lands. `Copy` is the functional update: `u = t[i]$~ v`
        // must leave `t` alone, so the root is copied first. When the result
        // goes back into the root's own variable the copy only made a second
        // owner of the collection, and the write then copied all of it — every
        // `t[i]$~ v` cost the size of `t` (ZYVM-013). `Own` writes into the
        // register that already holds it; `State(g)` does the same for module
        // state, letting go of the slot's reference first (ZYVM-003).
        let land = |ctx: &mut FunctionCtx, root: Reg| -> Result<Reg, CompileError> {
            match receiver {
                Receiver::Copy => {
                    let dst = ctx.alloc_temp()?;
                    ctx.emit(Instruction::CopyReg(dst, root));
                    Ok(dst)
                }
                Receiver::Own(None) => Ok(root),
                Receiver::Own(Some(g)) | Receiver::State(g) => {
                    ctx.emit(Instruction::DetachGlobal(g, root));
                    Ok(root)
                }
            }
        };
        // The assigned variable's name, interned once, so the VM can name it in
        // the refusal exactly as the tree-walker does.
        let target = match in_place {
            Some(name) => Some(self.intern_string(name)),
            None => None,
        };
        let deep_set = move |dst, path, val| match target {
            Some(idx) => Instruction::DeepSetInPlace(dst, path, val, idx),
            None => Instruction::DeepSet(dst, path, val),
        };
        // One step: the same write, the step in its own register.
        let set_one = move |dst, step, val| match target {
            Some(idx) => Instruction::SetOneInPlace(dst, step, val, idx),
            None => Instruction::SetOne(dst, step, val),
        };
        match cu.target.unwrap_group() {
            // Single-level: arr[i]$~ val, t[i]$~ val, nt["field"]$~ val.
            // Routed through DeepSet (not ArraySet) because $~ is the functional
            // update and must also accept positional tuples, which the mutating
            // ArraySet path rejects (tuple immutability for `t[i] = val`).
            Expr::Index(idx_expr) => {
                // Same evaluation order as the tree-walker: collection, index, value
                let r_arr = self.compile_expr(&idx_expr.array, ctx)?;
                let r_idx = self.compile_expr(&idx_expr.index, ctx)?;
                let (r_val, edit) = self.compile_element_value(&cu.value, receiver, ctx)?;
                if let Receiver::State(g) = receiver {
                    Self::release_state_temps(g, &edit.keeping(&[r_arr, r_idx, r_val]), ctx);
                }
                let dst = land(ctx, r_arr)?;
                edit.emit_before(dst, r_idx, r_val, false, ctx);
                ctx.emit(set_one(dst, r_idx, r_val));
                edit.emit_after(r_val, ctx);
                Ok(dst)
            }
            // Deep: arr[i>j>…]$~ val
            Expr::DeepIndex(di) => {
                // Left to right: the root, then the steps, then the value — as
                // `t[i]$~ v` already did. The root used to be read after the
                // steps, here and in the tree-walker, so a step that wrote it
                // (`m[(f())>1]$~ v`) had its write edited instead of
                // overwritten, where zyjs answered the other way (GLB-115).
                if di.path.steps.iter().any(|s| s.range_end.is_some()) {
                    return Err(CompileError::Unsupported(
                        "deep update ($~) does not support ranges in the path".into(),
                    ));
                }
                let r_root = self.compile_expr(&di.array, ctx)?;
                let r_path = ctx.alloc_temp()?;
                ctx.emit(Instruction::NewArray(r_path));
                for step in &di.path.steps {
                    let r_i = self.compile_expr(&step.index, ctx)?;
                    ctx.emit(Instruction::ArrayPush(r_path, r_i));
                }
                let (r_val, edit) = self.compile_element_value(&cu.value, receiver, ctx)?;
                if let Receiver::State(g) = receiver {
                    Self::release_state_temps(g, &edit.keeping(&[r_root, r_path, r_val]), ctx);
                }
                let dst = land(ctx, r_root)?;
                edit.emit_before(dst, r_path, r_val, true, ctx);
                ctx.emit(deep_set(dst, r_path, r_val));
                edit.emit_after(r_val, ctx);
                Ok(dst)
            }
            // By name: d.k$~ val — the same access as d["k"]$~ val, so it
            // builds the same one-step path with the field as its key. The
            // tree-walker resolves it to `Value::String(field)`; this is that,
            // interned.
            Expr::MemberAccess(ma) if !ma.is_module_access => {
                let r_obj = self.compile_expr(&ma.object, ctx)?;
                let r_key = ctx.alloc_temp()?;
                let key_idx = self.intern_string(&ma.field);
                ctx.emit(Instruction::LoadStr(r_key, key_idx));
                let (r_val, edit) = self.compile_element_value(&cu.value, receiver, ctx)?;
                if let Receiver::State(g) = receiver {
                    Self::release_state_temps(g, &edit.keeping(&[r_obj, r_key, r_val]), ctx);
                }
                let dst = land(ctx, r_obj)?;
                edit.emit_before(dst, r_key, r_val, false, ctx);
                ctx.emit(set_one(dst, r_key, r_val));
                edit.emit_after(r_val, ctx);
                Ok(dst)
            }
            _ => Err(CompileError::Unsupported("collection update on non-index expr".into())),
        }
    }

    fn compile_collection_slice(
        &mut self,
        cs: &zymbol_ast::CollectionSliceExpr,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        let mark = ctx.live_temps.len();
        let r_coll = self.compile_expr(&cs.collection, ctx)?;
        // Pre-allocate both bounds consecutively BEFORE any compile_expr calls, so
        // r_hi == r_lo + 1 is always guaranteed (VM reads lo_reg and lo_reg+1).
        let (r_lo, r_hi) = ctx.alloc_temp_pair()?; // r_hi == r_lo + 1

        // Fill r_lo with start value
        if let Some(start) = &cs.start {
            let r_start = self.compile_expr(start, ctx)?;
            ctx.emit(Instruction::CopyReg(r_lo, r_start));
        } else {
            ctx.emit(Instruction::LoadInt(r_lo, 1));
        }

        // Fill r_hi with end value
        if let Some(end) = &cs.end {
            let r_end = self.compile_expr(end, ctx)?;
            // The count travels as a COUNT: folding it into an end made
            // `$[2:0]` arrive as `2..1`, which D3 now reads as a direction.
            ctx.emit(Instruction::CopyReg(r_hi, r_end));
        } else {
            // To the end, which the slice itself knows. Asking the length
            // first made what has none answer about its length.
            ctx.emit(Instruction::LoadInt(r_hi, zymbol_common::num::OPEN_END));
        }
        let coll_ty = ctx.get_reg_type(r_coll);
        let dst = ctx.dst_over(r_coll, mark)?;
        if coll_ty == StaticType::String {
            ctx.emit(if cs.count_based { Instruction::StrSliceCount(dst, r_coll, r_lo) }
                     else { Instruction::StrSlice(dst, r_coll, r_lo) });
            ctx.set_reg_type(dst, StaticType::String);
        } else {
            ctx.emit(if cs.count_based { Instruction::ArraySliceCount(dst, r_coll, r_lo) }
                     else { Instruction::ArraySlice(dst, r_coll, r_lo) });
        }
        Ok(dst)
    }

    fn compile_collection_insert(
        &mut self,
        ci: &zymbol_ast::CollectionInsertExpr,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        let r_coll = self.compile_expr(&ci.collection, ctx)?;
        let r_idx  = self.compile_expr(&ci.index, ctx)?;
        let r_elem = self.compile_expr(&ci.element, ctx)?;
        let dst = ctx.alloc_temp()?;
        ctx.emit(Instruction::CopyReg(dst, r_coll));
        ctx.emit(Instruction::ArrayInsert(dst, r_idx, r_elem));
        Ok(dst)
    }

    fn compile_collection_remove_value(
        &mut self,
        cv: &zymbol_ast::CollectionRemoveValueExpr,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        let r_coll = self.compile_expr(&cv.collection, ctx)?;
        let r_val  = self.compile_expr(&cv.value, ctx)?;
        let dst = ctx.alloc_temp()?;
        ctx.emit(Instruction::CopyReg(dst, r_coll));
        ctx.emit(Instruction::ArrayRemoveValue(dst, r_val));
        Ok(dst)
    }

    fn compile_collection_remove_all(
        &mut self,
        ca: &zymbol_ast::CollectionRemoveAllExpr,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        let r_coll = self.compile_expr(&ca.collection, ctx)?;
        let r_val  = self.compile_expr(&ca.value, ctx)?;
        let dst = ctx.alloc_temp()?;
        ctx.emit(Instruction::CopyReg(dst, r_coll));
        ctx.emit(Instruction::ArrayRemoveAll(dst, r_val));
        Ok(dst)
    }

    fn compile_collection_remove_range(
        &mut self,
        cr: &zymbol_ast::CollectionRemoveRangeExpr,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        let r_coll = self.compile_expr(&cr.collection, ctx)?;
        let r_lo = self.compile_remove_range_bounds(cr, ctx)?;
        let dst = ctx.alloc_temp()?;
        ctx.emit(Instruction::CopyReg(dst, r_coll));
        ctx.emit(Self::remove_range_instruction(cr, dst, r_lo));
        Ok(dst)
    }

    /// The two bounds of `$-[a..b]` / `$-[a:n]`, in a consecutive pair whose
    /// first register is returned: the VM reads `lo` and `lo + 1`.
    fn compile_remove_range_bounds(
        &mut self,
        cr: &zymbol_ast::CollectionRemoveRangeExpr,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        // Pre-allocate both bounds consecutively BEFORE any compile_expr calls, so
        // r_hi == r_lo + 1 is always guaranteed (VM reads lo_reg and lo_reg+1).
        let (r_lo, r_hi) = ctx.alloc_temp_pair()?; // r_hi == r_lo + 1

        // Fill r_lo with start value
        if let Some(start) = &cr.start {
            let r_start = self.compile_expr(start, ctx)?;
            ctx.emit(Instruction::CopyReg(r_lo, r_start));
        } else {
            ctx.emit(Instruction::LoadInt(r_lo, 1));
        }

        // Fill r_hi with end value
        if let Some(end) = &cr.end {
            let r_end = self.compile_expr(end, ctx)?;
            // The count travels as a COUNT, like the slice's does since step
            // 4.4. Folding it into an end (`AddInt` + `SubIntImm`) made the VM
            // unable to tell `$-[1:-1]` from `$-[1..0]`, so it reported the end
            // where the reader wrote a count, and refused `$-[1:0]`, which asks
            // to remove nothing.
            ctx.emit(Instruction::CopyReg(r_hi, r_end));
        } else {
            // `$-[start:]` has no count; removing to the end is the range form.
            ctx.emit(Instruction::LoadInt(r_hi, zymbol_common::num::OPEN_END));
        }
        Ok(r_lo)
    }

    /// The instruction that removes the run, by range or by count.
    fn remove_range_instruction(cr: &zymbol_ast::CollectionRemoveRangeExpr, target: Reg, r_lo: Reg) -> Instruction {
        if cr.count_based && cr.end.is_some() {
            Instruction::ArrayRemoveCount(target, r_lo)
        } else {
            Instruction::ArrayRemoveRange(target, r_lo)
        }
    }

    fn compile_collection_map(
        &mut self,
        cm: &zymbol_ast::CollectionMapExpr,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        // Fusion: (str $/ sep) $> fn  →  StrSplitMap (no intermediate Vec<Value>)
        if let zymbol_ast::Expr::StringSplit(split) = cm.collection.as_ref() {
            let r_str = self.compile_expr(&split.string, ctx)?;
            let r_sep = self.compile_expr(&split.delimiter, ctx)?;
            let r_fn  = self.compile_expr(&cm.lambda, ctx)?;
            let dst   = ctx.alloc_temp()?;
            ctx.emit(Instruction::StrSplitMap(dst, r_str, r_sep, r_fn));
            return Ok(dst);
        }
        self.compile_hof_loop(0, &cm.collection, None, &cm.lambda, ctx)
    }

    fn compile_collection_filter(
        &mut self,
        cf: &zymbol_ast::CollectionFilterExpr,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        // Fusion: (str $/ sep) $| fn  →  StrSplitFilter
        if let zymbol_ast::Expr::StringSplit(split) = cf.collection.as_ref() {
            let r_str = self.compile_expr(&split.string, ctx)?;
            let r_sep = self.compile_expr(&split.delimiter, ctx)?;
            let r_fn  = self.compile_expr(&cf.lambda, ctx)?;
            let dst   = ctx.alloc_temp()?;
            ctx.emit(Instruction::StrSplitFilter(dst, r_str, r_sep, r_fn));
            return Ok(dst);
        }
        self.compile_hof_loop(1, &cf.collection, None, &cf.lambda, ctx)
    }

    fn compile_collection_reduce(
        &mut self,
        cr: &zymbol_ast::CollectionReduceExpr,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        // Fusion: (str $/ sep) $< (init, fn)  →  StrSplitReduce
        if let zymbol_ast::Expr::StringSplit(split) = cr.collection.as_ref() {
            let r_str  = self.compile_expr(&split.string, ctx)?;
            let r_sep  = self.compile_expr(&split.delimiter, ctx)?;
            let r_init = self.compile_expr(&cr.initial, ctx)?;
            let r_fn   = self.compile_expr(&cr.lambda, ctx)?;
            let dst    = ctx.alloc_temp()?;
            ctx.emit(Instruction::StrSplitReduce(dst, r_str, r_sep, r_init, r_fn));
            return Ok(dst);
        }
        self.compile_hof_loop(2, &cr.collection, Some(&cr.initial), &cr.lambda, ctx)
    }

    /// `$>` (kind 0), `$|` (1) and `$<` (2) on the VM's own frames: one
    /// `HofNext` per element calls the lambda as `CallDynamic` would, and the
    /// lambda's `Return` comes back to it. They used to be `ArrayMap`/
    /// `ArrayFilter`/`ArrayReduce`, which re-entered the VM's loop from Rust
    /// through `call_callable` for every element (2026-10-17). The operands are
    /// evaluated in the same order as before — the collection, the initial
    /// value, the lambda — and `HofItems` checks them in the same order and
    /// words.
    fn compile_hof_loop(
        &mut self,
        kind: u8,
        collection: &Expr,
        initial: Option<&Expr>,
        lambda: &Expr,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        let r_coll = self.compile_expr(collection, ctx)?;
        let r_init = match initial {
            Some(e) => Some(self.compile_expr(e, ctx)?),
            None => None,
        };
        let r_fn = self.compile_expr(lambda, ctx)?;
        let r_items = ctx.alloc_temp()?;
        ctx.emit(Instruction::HofItems(r_items, r_coll, r_fn, kind));
        let r_i = ctx.alloc_temp()?;
        ctx.emit(Instruction::LoadInt(r_i, 0));
        let r_out = ctx.alloc_temp()?;
        let r_keep = ctx.alloc_temp()?;
        // The results of `$>`/`$|`, or the accumulator of `$<`.
        let r_acc = ctx.alloc_temp()?;
        match r_init {
            Some(init) => { ctx.emit(Instruction::CopyReg(r_acc, init)); }
            None => { ctx.emit(Instruction::NewArray(r_acc)); }
        }
        // Runs once per item and once more past the last: each call returns to
        // it, and it falls through when the items are done.
        ctx.emit(Instruction::HofNext(kind, r_items, r_i, r_acc, r_out, r_keep, r_fn));
        // Nothing of the loop outlives it in a register.
        ctx.emit(Instruction::LoadUnit(r_out));
        ctx.emit(Instruction::LoadUnit(r_keep));
        ctx.emit(Instruction::LoadUnit(r_items));

        let dst = ctx.alloc_temp()?;
        if kind == 2 {
            ctx.emit(Instruction::MoveReg(dst, r_acc));
        } else {
            ctx.emit(Instruction::HofRebuild(dst, r_coll, r_acc));
        }
        Ok(dst)
    }

    fn compile_collection_sort(
        &mut self,
        cs: &zymbol_ast::CollectionSortExpr,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        let r_arr = self.compile_expr(&cs.collection, ctx)?;
        let dst = ctx.alloc_temp()?;
        let r_fn = if let Some(ref cmp) = cs.comparator {
            self.compile_expr(cmp, ctx)?
        } else {
            u16::MAX  // sentinel: no comparator → natural order
        };
        ctx.emit(Instruction::ArraySort(dst, r_arr, cs.ascending, r_fn));
        Ok(dst)
    }

    // ── 4E: Lambda with closure capture ──────────────────────────────────────

    fn compile_lambda(
        &mut self,
        lam: &zymbol_ast::LambdaExpr,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        // Collect free variables (variables used in the body that come from the enclosing scope)
        // A name that is module state has no register to be found by (GLB-119),
        // so it was never a free variable: the body loaded it from the module's
        // slot when it RAN. `f = k -> t[k]  t[1]$~ 500  <~ f(1)` answered 500
        // where the same lines over a local answer 5, and where the other two
        // engines answer 5 (ZYVM-021, decided 2026-10-10: a lambda captures the
        // module's state as it captures anything else). They are given a
        // register for the length of the search, and the ones the body names
        // are captured by value below.
        let state_names: Vec<String> = self.global_var_map.keys()
            .filter(|n| !ctx.params.contains(*n)
                && !ctx.register_map.contains_key(*n)
                && !lam.params.contains(*n))
            .cloned()
            .collect();
        for name in &state_names {
            ctx.register_map.insert(name.clone(), Reg::MAX);
        }
        let mut free_vars = collect_free_vars(&lam.body, &lam.params, ctx);
        for name in &state_names {
            ctx.register_map.remove(name);
        }
        // One the body assigns before it reads is not free, and is the
        // lambda's own all the same: a lambda writes only the names it declares.
        if let LambdaBody::Block(block) = &lam.body {
            let mentioned = zymbol_semantic::mentioned_names(block);
            for name in &state_names {
                if mentioned.contains(name) && !free_vars.contains(name) {
                    free_vars.push(name.clone());
                }
            }
        }

        let lambda_name = format!("<lambda#{}>", self.functions.len());
        let func_idx = self.functions.len() as FuncIdx;
        self.functions.push(Chunk::new(&lambda_name));
        self.function_index.insert(lambda_name.clone(), func_idx);

        let mut lambda_ctx = self.new_ctx(&lambda_name);
        if let LambdaBody::Block(block) = &lam.body {
            destroyed_names(&block.statements, &mut lambda_ctx.destroyable);
        }
        // Params occupy registers [0..num_params)
        for param in &lam.params {
            lambda_ctx.alloc_reg(param)?;
            lambda_ctx.params.insert(param.clone());
        }
        let num_params = lam.params.len() as u16;
        // Upvalues occupy registers [num_params..num_params+k) in the lambda's chunk
        for fv in &free_vars {
            lambda_ctx.alloc_reg(fv)?;
            // Inside the lambda the captured value is the lambda's own, like a
            // parameter: reads and writes go to its register, not to the slot.
            if state_names.contains(fv) {
                lambda_ctx.params.insert(fv.clone());
            }
        }

        match &lam.body {
            LambdaBody::Expr(body_expr) => {
                let r = self.compile_expr(body_expr, &mut lambda_ctx)?;
                lambda_ctx.emit(Instruction::Return(r));
            }
            LambdaBody::Block(block) => {
                self.compile_block(block, &mut lambda_ctx)?;
                let t = lambda_ctx.alloc_temp()?;
                lambda_ctx.emit(Instruction::LoadUnit(t));
                lambda_ctx.emit(Instruction::Return(t));
            }
        }

        let chunk = lambda_ctx.into_chunk(num_params);
        self.functions[func_idx as usize] = chunk;

        let dst = ctx.alloc_temp()?;
        if free_vars.is_empty() {
            ctx.emit(Instruction::MakeLambda(dst, func_idx));
        } else {
            // Capture the registers from the caller's frame
            let mut captured: Vec<Reg> = Vec::with_capacity(free_vars.len());
            for v in &free_vars {
                captured.push(match self.global_var_map.get(v).copied() {
                    Some(slot) if state_names.contains(v) => {
                        let r = ctx.alloc_temp()?;
                        ctx.emit(Instruction::LoadGlobal(r, slot));
                        r
                    }
                    _ => ctx.get_reg(v)?,
                });
            }
            ctx.emit(Instruction::MakeClosure(dst, func_idx, captured));
        }
        Ok(dst)
    }

    // ── 4C: String interpolation ─────────────────────────────────────────────

    /// Compile a string that may contain `{var}` interpolation.
    fn compile_interpolated_string(
        &mut self,
        s: &str,
        span: zymbol_span::Span,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        let parts = self.interpolation_parts(s, span, ctx)?;
        if parts.len() == 1 {
            if let BuildPart::Lit(idx) = &parts[0] {
                let dst = ctx.alloc_temp()?;
                ctx.emit(Instruction::LoadStr(dst, *idx));
                ctx.set_reg_type(dst, StaticType::String);
                return Ok(dst);
            }
        }
        let dst = ctx.alloc_temp()?;
        ctx.emit(Instruction::BuildStr(dst, parts));
        ctx.set_reg_type(dst, StaticType::String);
        Ok(dst)
    }

    /// The pieces of an interpolated string: `Lit` for the text as written, `Reg`
    /// for each `{var}`. `BuildStr` joins them; `BashExec` keeps them apart, the
    /// text being the command and each value one quoted word (G2).
    fn interpolation_parts(
        &mut self,
        s: &str,
        span: zymbol_span::Span,
        ctx: &mut FunctionCtx,
    ) -> Result<Vec<BuildPart>, CompileError> {
        // Parse `{...}` patterns
        let mut parts: Vec<BuildPart> = Vec::new();
        let mut current_lit = String::new();
        let mut chars = s.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '{' {
                if chars.peek() == Some(&'{') {
                    chars.next();
                    current_lit.push('{');
                } else {
                    // Collect variable name until '}'
                    let mut var_name = String::new();
                    for vc in chars.by_ref() {
                        if vc == '}' { break; }
                        var_name.push(vc);
                    }
                    if !current_lit.is_empty() {
                        // Resolve \x01 sentinel (from \{ escape) to literal {
                        let resolved = current_lit.replace('\x01', "{").replace('\x02', "}");
                        let idx = self.intern_string(&resolved);
                        parts.push(BuildPart::Lit(idx));
                        current_lit.clear();
                    }
                    // Get the register for the variable
                    if let Ok(r) = ctx.get_reg(&var_name) {
                        if self.destroyed_locally(&var_name, ctx) {
                            let nidx = self.intern_string(&var_name) as u16;
                            ctx.emit(Instruction::CheckAlive(r, nidx));
                        }
                        self.check_born(&var_name, ctx);
                        parts.push(BuildPart::Reg(r));
                    } else if let Some(mc) = self.global_consts.get(&var_name).cloned() {
                        // A top-level constant, which is in scope inside every
                        // function body but has no local register. Without this
                        // the name fell through to the literal-text branch and
                        // `"{DIR}/f.txt"` compiled to the eight characters
                        // `{DIR}` — silently, and only inside functions, and
                        // only under the VM.
                        let r = self.emit_module_const(&mc, ctx)?;
                        parts.push(BuildPart::Reg(r));
                    } else if let Some(&gvar_idx) = self.global_var_map.get(&var_name) {
                        // Module-level mutable state, same reasoning.
                        let r = ctx.alloc_temp()?;
                        ctx.emit(Instruction::LoadGlobal(r, gvar_idx));
                        parts.push(BuildPart::Reg(r));
                    } else if let Some(&gvar_idx) = self.file_var_map.get(&var_name) {
                        // A script's file variable, read as `x` alone reads it:
                        // LoadGlobal is also what refuses one destroyed with `\`
                        // (GLB-025), where this used to fall to the literal text.
                        let r = ctx.alloc_temp()?;
                        ctx.emit(Instruction::LoadGlobal(r, gvar_idx));
                        parts.push(BuildPart::Reg(r));
                    } else if self.function_index.contains_key(&var_name)
                        || self.module_scope.contains_key(&var_name)
                    {
                        // A named function, read as the value `f` alone is —
                        // captures and module siblings included, which is why
                        // it goes through the identifier's own path. It used to
                        // fall to the literal branch: `{f}` printed itself while
                        // `>> f` printed <funct/1> (GLB-018 H).
                        let ident = Expr::Identifier(zymbol_ast::IdentifierExpr::new(var_name.clone(), span));
                        let r = self.compile_expr(&ident, ctx)?;
                        parts.push(BuildPart::Reg(r));
                    } else if self.in_function_body {
                        // What `x` alone does here: a name that no longer
                        // resolves in a function body — a local destroyed with
                        // `\` — is refused at run time (GLB-025).
                        let msg = format!("'{}' is undefined — did you mean '{}°' (hot definition)?", var_name, var_name);
                        let idx = self.intern_string(&msg);
                        ctx.emit(Instruction::RaiseError(idx));
                        let text = format!("{{{}}}", var_name);
                        let lit = self.intern_string(&text);
                        parts.push(BuildPart::Lit(lit));
                    } else {
                        // Genuinely unknown — the analyzer refuses it first
                        // (GLB-018 A); literal text is only the backstop.
                        let text = format!("{{{}}}", var_name);
                        let idx = self.intern_string(&text);
                        parts.push(BuildPart::Lit(idx));
                    }
                }
            } else if c == '}' && chars.peek() == Some(&'}') {
                chars.next();
                current_lit.push('}');
            } else {
                current_lit.push(c);
            }
        }
        if !current_lit.is_empty() {
            // Resolve \x01 sentinel (from \{ escape) to literal {
            let resolved = current_lit.replace('\x01', "{").replace('\x02', "}");
            let idx = self.intern_string(&resolved);
            parts.push(BuildPart::Lit(idx));
        }
        Ok(parts)
    }

    // ── 4C: For-each over arrays ─────────────────────────────────────────────

    fn compile_foreach_loop(
        &mut self,
        lp: &zymbol_ast::Loop,
        ctx: &mut FunctionCtx,
    ) -> Result<(), CompileError> {
        let iter_var = lp.iterator_var.as_ref().unwrap();
        let iterable = lp.iterable.as_ref().unwrap();

        let mark = ctx.live_temps.len();
        let r_src = self.compile_expr(iterable, ctx)?;
        // Over a register of the loop's own: when the iterable is a bare name,
        // `r_src` IS the variable, and a body that rewrote it was walked over
        // the new value with the length of the old one (ZYVM-024). Over the
        // temporary it came in, otherwise, which would be one more owner.
        let r_coll = ctx.dst_over(r_src, mark)?;
        ctx.emit(Instruction::IterOver(r_coll, r_src));

        let r_len = ctx.alloc_temp()?;
        let r_idx = ctx.alloc_temp()?;
        let turned = !ctx.in_scope(iter_var);
        let (r_item, item_slot) = self.binding_target(iter_var, ctx)?;
        let r_cmp = ctx.alloc_temp()?;
        ctx.emit(Instruction::ArrayLen(r_len, r_coll));
        // `r_idx` counts the turns, `r_cur` is the place (ZYVM-025).
        ctx.emit(Instruction::LoadInt(r_idx, 1));
        let r_cur = ctx.alloc_temp()?;
        ctx.emit(Instruction::LoadInt(r_cur, 0));

        let scope = self.enter_loop(&lp.body, ctx)?;
        // Tested once on the way in — an empty collection runs nothing — and
        // after that by `IterStep`, at the end of each pass.
        ctx.emit(Instruction::CmpGt(r_cmp, r_idx, r_len));
        let exit_patch = ctx.emit(Instruction::JumpIf(r_cmp, 0));
        let body_label = ctx.current_label();
        ctx.loop_stack.push(LoopCtx {
            break_patches: Vec::new(),
            continue_patches: Vec::new(),
            label: lp.label.clone(),
            try_depth: ctx.try_stack.len(),
        });

        // `__zy_par` is the desugared pattern loop: a dictionary is handed over
        // as pairs there, and as bare keys everywhere else.
        ctx.emit(if iter_var == "__zy_par" {
            Instruction::IterNextPair(r_item, r_coll, r_cur)
        } else {
            Instruction::IterNext(r_item, r_coll, r_cur)
        });
        self.finish_binding(iter_var, r_item, item_slot, ctx);
        self.compile_block(&lp.body, ctx)?;
        let inc_label = ctx.current_label();
        ctx.emit(Instruction::IterStep(r_idx, r_len, body_label));
        let loop_end = ctx.current_label();
        ctx.patch_jump(exit_patch, loop_end);
        let lctx = ctx.loop_stack.pop().unwrap();
        for pos in lctx.break_patches    { ctx.patch_jump(pos, loop_end); }
        for pos in lctx.continue_patches { ctx.patch_jump(pos, inc_label); }
        // The loop is over, and so is its hold on what it walked.
        ctx.emit(Instruction::LoadUnit(r_coll));
        ctx.leave_loop(scope);
        if turned {
            ctx.dead.insert(iter_var.clone());
        }
        Ok(())
    }

    // ── 4C: Try / Catch / Finally ─────────────────────────────────────────────
    //
    // Bytecode layout (GLB-010):
    //
    //     TryBegin(H, save)       ; arm H, save the outer handler in `save`
    //     [body]
    //     TryEnd(save)            ; re-arm the outer handler
    //     Jump F
    //   H:
    //     TryLand(save, _err)     ; re-arm the outer handler; the error is PENDING
    //     LoadErrorKind(k)        ; typed clauses only
    //     … compare, JumpIfNot next …
    //     TryHandled(save)        ; this clause matched: nothing is pending now
    //     TryBegin(G, guard)      ; only with a `:>` — a clause that fails owes it
    //     [clause]
    //     TryEnd(guard)
    //     Jump F
    //   next: … the other clauses …
    //     Jump F                  ; nothing matched: the error stays pending
    //   G:
    //     TryLand(guard, _err2)   ; a clause failed: ITS error is pending
    //   F:
    //     TryBegin(C, cleanup)    ; a `:>` that fails must not hide the cause
    //     [finally]
    //     TryEnd(cleanup)
    //     Jump R
    //   C:
    //     TryLand(cleanup, _err3) ; its error is pending, over any other
    //     TryCause(cleanup, …)    ; … and is dropped if there was one (D-07)
    //     TryRethrow(cleanup)
    //   R:
    //     TryRethrow(save)        ; whatever is still pending leaves now
    //     TryRethrow(guard)
    //
    // The version before had one handler per frame and nothing pending, which is
    // why an inner `!?` stayed armed after it ended, why a filter that did not
    // match and a `:>` without a catch both swallowed the error, and why a
    // `:!` or `:>` that failed never reached the `!?` outside.

    /// Emit what leaving every `!?` above `down_to` owes, innermost first.
    ///
    /// Called before a `<~` (`down_to` 0: the frame goes, so all of them) and
    /// before an `@!`/`@>` (down to the loop it is aimed at). For each `!?`:
    ///
    ///   · left from its body: disarm it, then run its `:>`;
    ///   · left from a clause: disarm the guard, then run its `:>`;
    ///   · left from its `:>`: raise what that `:>` was carrying — an `@!` in a
    ///     cleanup does not swallow the error (tree-walker and browser engine
    ///     agree; Python's `break` in `finally` does, which is why this is
    ///     written down).
    ///
    /// Each `:>` copy is compiled as if it were in its own region, so a `<~`
    /// in it is discarded and an error in it goes to the `!?` outside.
    fn emit_try_exits(&mut self, ctx: &mut FunctionCtx, down_to: usize) -> Result<(), CompileError> {
        let n = ctx.try_stack.len();
        if n <= down_to {
            return Ok(());
        }
        let saved = std::mem::take(&mut ctx.try_stack);
        let mut result = Ok(());
        for k in (down_to..n).rev() {
            let t = saved[k].clone();
            match t.region {
                TryRegion::Body => { ctx.emit(Instruction::TryEnd(t.save)); }
                TryRegion::Catch => {
                    if let Some(g) = t.guard {
                        ctx.emit(Instruction::TryEnd(g));
                    }
                }
                TryRegion::Finally => {
                    if let Some(c) = t.cleanup {
                        ctx.emit(Instruction::TryEnd(c));
                    }
                    ctx.emit(Instruction::TryRethrow(t.save));
                    if let Some(g) = t.guard {
                        ctx.emit(Instruction::TryRethrow(g));
                    }
                    continue;
                }
            }
            if let Some(fin) = &t.finally {
                ctx.try_stack = saved[..k].to_vec();
                // Left with nothing pending: an error in this copy is the only one.
                ctx.try_stack.push(TryCtx { region: TryRegion::Finally, cleanup: None, ..t.clone() });
                ctx.exit_copies.push((k, Vec::new()));
                let in_view = match t.outer_err {
                    Some(r) => ctx.register_map.insert("_err".to_string(), r),
                    None => ctx.register_map.remove("_err"),
                };
                result = self.compile_finally_block(fin, ctx);
                match in_view {
                    Some(r) => { ctx.register_map.insert("_err".to_string(), r); }
                    None => { ctx.register_map.remove("_err"); }
                }
                let (_, ends) = ctx.exit_copies.pop().expect("pushed above");
                if result.is_err() {
                    break;
                }
                let end = ctx.current_label();
                for pos in ends {
                    ctx.patch_jump(pos, end);
                }
            }
        }
        ctx.try_stack = saved;
        result
    }

    fn compile_try(
        &mut self,
        ts: &TryStmt,
        ctx: &mut FunctionCtx,
    ) -> Result<(), CompileError> {
        let has_finally = ts.finally_clause.is_some();
        let finally = ts.finally_clause.as_ref().map(|f| std::rc::Rc::new(f.block.clone()));

        // `_err` is born as `m = …` is (MEM-7): the one already in view — of the
        // `:!` this `!?` stands in — is the one a clause here writes, and
        // otherwise it lives in the clause and ends with it. A register of its
        // own for each `!?`, left in the map, made the outer clause read the
        // inner one's after it, and Unit where the inner one had not failed
        // (GLB-196).
        let outer_err = ctx.register_map.get("_err").copied();
        let save = ctx.alloc_temp()?;
        let r_err = ctx.alloc_temp()?;
        // One guard for the whole statement: only one clause ever runs.
        let guard = if has_finally && !ts.catch_clauses.is_empty() {
            Some(ctx.alloc_temp()?)
        } else {
            None
        };

        // ── body ──
        let try_begin_pos = ctx.emit(Instruction::TryBegin(0, save));
        ctx.try_stack.push(TryCtx { region: TryRegion::Body, save, guard, cleanup: None, finally: finally.clone(), outer_err });
        let scope = ctx.save_scope();
        let body = self.compile_block(&ts.try_block, ctx);
        ctx.try_stack.pop();
        body?;
        ctx.leave_scope(scope);
        ctx.emit(Instruction::TryEnd(save));
        let mut to_finally = vec![ctx.emit_jump_placeholder()];

        // ── handler ──
        let handler = ctx.current_label();
        ctx.patch_try_begin(try_begin_pos, handler);
        ctx.emit(Instruction::TryLand(save, r_err));
        ctx.let_go_of_failed(try_begin_pos);
        if outer_err.is_none() {
            ctx.register_map.insert("_err".to_string(), r_err);
        }

        let mut guard_begins: Vec<usize> = Vec::new();
        let typed = ts.catch_clauses.iter()
            .any(|c| matches!(&c.error_type, Some(et) if et.name != "_"));
        let r_kind = if typed {
            let r = ctx.alloc_temp()?;
            ctx.emit(Instruction::LoadErrorKind(r));
            Some(r)
        } else {
            None
        };
        for clause in &ts.catch_clauses {
            let skip = match (&clause.error_type, r_kind) {
                (Some(et), Some(r_kind)) if et.name != "_" => {
                    let r_cmp_str = ctx.alloc_temp()?;
                    let r_eq = ctx.alloc_temp()?;
                    let kind_idx = self.intern_string(&et.name);
                    ctx.emit(Instruction::LoadStr(r_cmp_str, kind_idx));
                    ctx.emit(Instruction::CmpEq(r_eq, r_kind, r_cmp_str));
                    Some(ctx.emit_jump_if_not_placeholder(r_eq))
                }
                _ => None,
            };
            ctx.emit(Instruction::TryHandled(save));
            if let Some(outer) = outer_err {
                ctx.emit(Instruction::CopyReg(outer, r_err));
            }
            if let Some(g) = guard {
                guard_begins.push(ctx.emit(Instruction::TryBegin(0, g)));
            }
            ctx.try_stack.push(TryCtx { region: TryRegion::Catch, save, guard, cleanup: None, finally: finally.clone(), outer_err });
            let scope = ctx.save_scope();
            let block = self.compile_block(&clause.block, ctx);
            ctx.try_stack.pop();
            block?;
            ctx.leave_scope(scope);
            if let Some(g) = guard {
                ctx.emit(Instruction::TryEnd(g));
            }
            to_finally.push(ctx.emit_jump_placeholder());
            match skip {
                Some(skip) => {
                    let next = ctx.current_label();
                    ctx.patch_jump(skip, next);
                }
                // A clause with no type catches everything: the ones after it
                // can never run.
                None => break,
            }
        }
        if outer_err.is_none() {
            ctx.register_map.remove("_err");
        }
        // Nothing matched (or there was no clause): the error stays pending.
        to_finally.push(ctx.emit_jump_placeholder());

        // ── guard: a clause that failed ──
        if let Some(g) = guard {
            let guard_label = ctx.current_label();
            for pos in guard_begins {
                ctx.patch_try_begin(pos, guard_label);
            }
            let r_err2 = ctx.alloc_temp()?;
            ctx.emit(Instruction::TryLand(g, r_err2));
            ctx.let_go_of_failed(handler as usize);
        }

        // ── finally, then whatever is still pending ──
        let finally_label = ctx.current_label();
        for pos in to_finally {
            ctx.patch_jump(pos, finally_label);
        }
        if let Some(fin) = &finally {
            let cleanup = ctx.alloc_temp()?;
            let begin = ctx.emit(Instruction::TryBegin(0, cleanup));
            ctx.try_stack.push(TryCtx {
                region: TryRegion::Finally, save, guard, cleanup: Some(cleanup), finally: finally.clone(), outer_err,
            });
            let block = self.compile_finally_block(fin, ctx);
            ctx.try_stack.pop();
            block?;
            ctx.emit(Instruction::TryEnd(cleanup));
            let done = ctx.emit_jump_placeholder();
            let failed = ctx.current_label();
            ctx.patch_try_begin(begin, failed);
            let r_err3 = ctx.alloc_temp()?;
            ctx.emit(Instruction::TryLand(cleanup, r_err3));
            ctx.let_go_of_failed(begin);
            ctx.emit(Instruction::TryCause(cleanup, save, guard.unwrap_or(save)));
            ctx.emit(Instruction::TryRethrow(cleanup));
            let after = ctx.current_label();
            ctx.patch_jump(done, after);
        }
        ctx.emit(Instruction::TryRethrow(save));
        if let Some(g) = guard {
            ctx.emit(Instruction::TryRethrow(g));
        }
        Ok(())
    }

    // ── BashExec ─────────────────────────────────────────────────────────────

    fn compile_bash_exec(
        &mut self,
        be: &zymbol_ast::BashExecExpr,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        // The text written in the command is `Lit` and goes to the shell as it is;
        // every value is a `Reg`, which the VM turns into quoted words (G2, decided
        // by the author on 2026-10-21). Everything used to be a `Reg`, pasted in.
        let mut parts: Vec<BuildPart> = Vec::new();
        for arg in &be.args {
            if let Expr::Literal(lit) = arg {
                match &lit.value {
                    Literal::String(s) => {
                        let idx = self.intern_string(&s.replace('\x01', "{").replace('\x02', "}"));
                        parts.push(BuildPart::Lit(idx));
                        continue;
                    }
                    // A character written in the command is written text too.
                    Literal::Char(c) => {
                        let idx = self.intern_string(&c.to_string());
                        parts.push(BuildPart::Lit(idx));
                        continue;
                    }
                    Literal::InterpolatedString(s) => {
                        let pieces = self.interpolation_parts(s, lit.span, ctx)?;
                        parts.extend(pieces);
                        continue;
                    }
                    _ => {}
                }
            }
            let r = self.compile_expr(arg, ctx)?;
            parts.push(BuildPart::Reg(r));
        }
        let dst = ctx.alloc_temp()?;
        ctx.emit(Instruction::BashExec(dst, parts));
        ctx.set_reg_type(dst, StaticType::String);
        Ok(dst)
    }

    // ── Format expressions ────────────────────────────────────────────────────

    fn compile_format(
        &mut self,
        fe: &zymbol_ast::FormatExpr,
        ctx: &mut FunctionCtx,
    ) -> Result<Reg, CompileError> {
        let r = self.compile_expr(&fe.expr, ctx)?;
        let dst = ctx.alloc_temp()?;

        // A written count becomes an immediate; a computed one is evaluated
        // into a register and the `*Dyn` opcode reads it (GAP-ZYB-001).
        let (prec_kind, prec) = match &fe.precision {
            None => (0u8, None),
            Some(PrecisionOp::Round(p)) => (1u8, Some(p)),
            Some(PrecisionOp::Truncate(p)) => (2u8, Some(p)),
        };
        let prec_literal = prec.and_then(|p| p.literal());
        let prec_reg = match (prec, prec_literal) {
            (Some(zymbol_ast::Precision::Dynamic(e)), _) => Some(self.compile_expr(e, ctx)?),
            _ => None,
        };

        match (fe.kind, prec_reg) {
            (FormatKind::Thousands, None) => {
                ctx.emit(Instruction::FmtThousands(dst, r, prec_kind, prec_literal.unwrap_or(0)))
            }
            (FormatKind::Scientific, None) => {
                ctx.emit(Instruction::FmtScientific(dst, r, prec_kind, prec_literal.unwrap_or(0)))
            }
            (FormatKind::Thousands, Some(pr)) => {
                ctx.emit(Instruction::FmtThousandsDyn(dst, r, prec_kind, pr))
            }
            (FormatKind::Scientific, Some(pr)) => {
                ctx.emit(Instruction::FmtScientificDyn(dst, r, prec_kind, pr))
            }
        };
        ctx.set_reg_type(dst, StaticType::String);
        Ok(dst)
    }
}

/// Whether evaluating `value` begins by reading the variable `name`: the edit
/// of a receiver, `x$+ v`, `x[1]$~ v`, `x + 1`.
fn starts_from(value: &Expr, name: &str) -> bool {
    let first = match value.unwrap_group() {
        Expr::Identifier(id) => return id.name == name,
        Expr::Binary(e) => &e.left,
        Expr::ConcatBuild(e) => &e.base,
        Expr::CollectionAppend(e) => &e.collection,
        Expr::CollectionInsert(e) => &e.collection,
        Expr::CollectionRemoveValue(e) => &e.collection,
        Expr::CollectionRemoveAll(e) => &e.collection,
        Expr::CollectionRemoveAt(e) => &e.collection,
        Expr::CollectionRemoveRange(e) => &e.collection,
        Expr::CollectionUpdate(e) => &e.target,
        Expr::Index(e) => &e.array,
        Expr::DeepIndex(e) => &e.array,
        Expr::MemberAccess(e) if !e.is_module_access => &e.object,
        _ => return false,
    };
    starts_from(first, name)
}

// ── 4E: Free-variable collection for closure capture ─────────────────────────

/// Collect free variables in a lambda body: identifiers that appear in `outer_ctx`
/// but are not lambda parameters or locally assigned in the body.
fn collect_free_vars(
    body: &LambdaBody,
    params: &[String],
    outer_ctx: &FunctionCtx,
) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut free = Vec::new();
    let mut locals: std::collections::HashSet<String> = params.iter().cloned().collect();
    match body {
        LambdaBody::Expr(e) => {
            collect_free_in_expr(e, &locals, outer_ctx, &mut seen, &mut free);
        }
        LambdaBody::Block(block) => {
            collect_free_in_stmts(&block.statements, &mut locals, outer_ctx, &mut seen, &mut free);
        }
    }
    free
}

fn collect_free_in_expr(
    expr: &Expr,
    locals: &std::collections::HashSet<String>,
    outer_ctx: &FunctionCtx,
    seen: &mut std::collections::HashSet<String>,
    free: &mut Vec<String>,
) {
    match expr {
        // Grouping parens are transparent
        Expr::Group(group) => collect_free_in_expr(&group.expr, locals, outer_ctx, seen, free),
        Expr::Identifier(id) => {
            if !locals.contains(&id.name) && outer_ctx.register_map.contains_key(&id.name)
                && seen.insert(id.name.clone()) {
                    free.push(id.name.clone());
                }
        }
        Expr::Binary(b) => {
            collect_free_in_expr(&b.left, locals, outer_ctx, seen, free);
            collect_free_in_expr(&b.right, locals, outer_ctx, seen, free);
        }
        Expr::Unary(u) => {
            collect_free_in_expr(&u.operand, locals, outer_ctx, seen, free);
        }
        Expr::FunctionCall(call) => {
            collect_free_in_expr(&call.callable, locals, outer_ctx, seen, free);
            for arg in &call.arguments {
                collect_free_in_expr(arg, locals, outer_ctx, seen, free);
            }
        }
        Expr::ArrayLiteral(arr) => {
            for elem in &arr.elements {
                collect_free_in_expr(elem, locals, outer_ctx, seen, free);
            }
        }
        Expr::Tuple(t) => {
            for elem in &t.elements {
                collect_free_in_expr(elem, locals, outer_ctx, seen, free);
            }
        }
        Expr::NamedTuple(nt) => {
            for (_, val) in &nt.fields {
                collect_free_in_expr(val, locals, outer_ctx, seen, free);
            }
        }
        Expr::MemberAccess(m) => {
            collect_free_in_expr(&m.object, locals, outer_ctx, seen, free);
        }
        Expr::Index(idx) => {
            collect_free_in_expr(&idx.array, locals, outer_ctx, seen, free);
            collect_free_in_expr(&idx.index, locals, outer_ctx, seen, free);
        }
        Expr::Range(r) => {
            collect_free_in_expr(&r.start, locals, outer_ctx, seen, free);
            collect_free_in_expr(&r.end, locals, outer_ctx, seen, free);
            if let Some(step) = &r.step {
                collect_free_in_expr(step, locals, outer_ctx, seen, free);
            }
        }
        Expr::Match(m) => {
            collect_free_in_expr(&m.scrutinee, locals, outer_ctx, seen, free);
            for case in &m.cases {
                collect_free_in_pattern(&case.pattern, locals, outer_ctx, seen, free);
                if let Some(v) = &case.value {
                    collect_free_in_expr(v, locals, outer_ctx, seen, free);
                }
                if let Some(block) = &case.block {
                    let mut branch_locals = locals.clone();
                    collect_free_in_stmts(&block.statements, &mut branch_locals, outer_ctx, seen, free);
                }
            }
        }
        Expr::Lambda(lam) => {
            // Nested lambda: its params shadow the current locals
            let mut inner_locals = locals.clone();
            for p in &lam.params {
                inner_locals.insert(p.clone());
            }
            match &lam.body {
                LambdaBody::Expr(e) => {
                    collect_free_in_expr(e, &inner_locals, outer_ctx, seen, free);
                }
                LambdaBody::Block(block) => {
                    let mut inner_locals_mut = inner_locals;
                    collect_free_in_stmts(&block.statements, &mut inner_locals_mut, outer_ctx, seen, free);
                }
            }
        }
        Expr::CollectionLength(op) => {
            collect_free_in_expr(&op.collection, locals, outer_ctx, seen, free);
        }
        Expr::CollectionAppend(op) => {
            collect_free_in_expr(&op.collection, locals, outer_ctx, seen, free);
            collect_free_in_expr(&op.element, locals, outer_ctx, seen, free);
        }
        Expr::CollectionInsert(op) => {
            collect_free_in_expr(&op.collection, locals, outer_ctx, seen, free);
            collect_free_in_expr(&op.index, locals, outer_ctx, seen, free);
            collect_free_in_expr(&op.element, locals, outer_ctx, seen, free);
        }
        Expr::CollectionRemoveValue(op) => {
            collect_free_in_expr(&op.collection, locals, outer_ctx, seen, free);
            collect_free_in_expr(&op.value, locals, outer_ctx, seen, free);
        }
        Expr::CollectionRemoveAll(op) => {
            collect_free_in_expr(&op.collection, locals, outer_ctx, seen, free);
            collect_free_in_expr(&op.value, locals, outer_ctx, seen, free);
        }
        Expr::CollectionRemoveAt(op) => {
            collect_free_in_expr(&op.collection, locals, outer_ctx, seen, free);
            collect_free_in_expr(&op.index, locals, outer_ctx, seen, free);
        }
        Expr::CollectionRemoveRange(op) => {
            collect_free_in_expr(&op.collection, locals, outer_ctx, seen, free);
            if let Some(s) = &op.start {
                collect_free_in_expr(s, locals, outer_ctx, seen, free);
            }
            if let Some(e) = &op.end {
                collect_free_in_expr(e, locals, outer_ctx, seen, free);
            }
        }
        Expr::CollectionFindAll(op) => {
            collect_free_in_expr(&op.collection, locals, outer_ctx, seen, free);
            collect_free_in_expr(&op.value, locals, outer_ctx, seen, free);
        }
        Expr::CollectionContains(op) => {
            collect_free_in_expr(&op.collection, locals, outer_ctx, seen, free);
            collect_free_in_expr(&op.element, locals, outer_ctx, seen, free);
        }
        Expr::CollectionUpdate(op) => {
            collect_free_in_expr(&op.target, locals, outer_ctx, seen, free);
            collect_free_in_expr(&op.value, locals, outer_ctx, seen, free);
        }
        Expr::CollectionSlice(op) => {
            collect_free_in_expr(&op.collection, locals, outer_ctx, seen, free);
            if let Some(s) = &op.start {
                collect_free_in_expr(s, locals, outer_ctx, seen, free);
            }
            if let Some(e) = &op.end {
                collect_free_in_expr(e, locals, outer_ctx, seen, free);
            }
        }
        Expr::CollectionMap(op) => {
            collect_free_in_expr(&op.collection, locals, outer_ctx, seen, free);
            collect_free_in_expr(&op.lambda, locals, outer_ctx, seen, free);
        }
        Expr::CollectionFilter(op) => {
            collect_free_in_expr(&op.collection, locals, outer_ctx, seen, free);
            collect_free_in_expr(&op.lambda, locals, outer_ctx, seen, free);
        }
        Expr::CollectionReduce(op) => {
            collect_free_in_expr(&op.collection, locals, outer_ctx, seen, free);
            collect_free_in_expr(&op.initial, locals, outer_ctx, seen, free);
            collect_free_in_expr(&op.lambda, locals, outer_ctx, seen, free);
        }
        Expr::NumericEval(op) => collect_free_in_expr(&op.expr, locals, outer_ctx, seen, free),
        Expr::TypeMetadata(op) => collect_free_in_expr(&op.expr, locals, outer_ctx, seen, free),
        Expr::Format(op) => {
            collect_free_in_expr(&op.expr, locals, outer_ctx, seen, free);
            if let Some(zymbol_ast::Precision::Dynamic(e)) = op.precision.as_ref().map(|p| p.precision()) {
                collect_free_in_expr(e, locals, outer_ctx, seen, free);
            }
        }
        Expr::BaseConversion(op) => collect_free_in_expr(&op.expr, locals, outer_ctx, seen, free),
        Expr::Round(op) => {
            collect_free_in_expr(&op.expr, locals, outer_ctx, seen, free);
            if let zymbol_ast::Precision::Dynamic(e) = &op.precision {
                collect_free_in_expr(e, locals, outer_ctx, seen, free);
            }
        }
        Expr::Trunc(op) => {
            collect_free_in_expr(&op.expr, locals, outer_ctx, seen, free);
            if let zymbol_ast::Precision::Dynamic(e) = &op.precision {
                collect_free_in_expr(e, locals, outer_ctx, seen, free);
            }
        }
        Expr::ErrorCheck(op) => collect_free_in_expr(&op.expr, locals, outer_ctx, seen, free),
        Expr::ErrorConstruct(e) => collect_free_in_expr(&e.message, locals, outer_ctx, seen, free),
        Expr::ErrorPropagate(op) => collect_free_in_expr(&op.expr, locals, outer_ctx, seen, free),
        Expr::Pipe(pipe) => {
            collect_free_in_expr(&pipe.left, locals, outer_ctx, seen, free);
            collect_free_in_expr(&pipe.callable, locals, outer_ctx, seen, free);
            for arg in &pipe.arguments {
                if let zymbol_ast::PipeArg::Expr(e) = arg {
                    collect_free_in_expr(e, locals, outer_ctx, seen, free);
                }
            }
        }
        Expr::StringRepeat(op) => {
            collect_free_in_expr(&op.string, locals, outer_ctx, seen, free);
            collect_free_in_expr(&op.count, locals, outer_ctx, seen, free);
        }
        Expr::StringReplace(op) => {
            collect_free_in_expr(&op.string, locals, outer_ctx, seen, free);
            collect_free_in_expr(&op.pattern, locals, outer_ctx, seen, free);
            collect_free_in_expr(&op.replacement, locals, outer_ctx, seen, free);
            if let Some(count) = &op.count {
                collect_free_in_expr(count, locals, outer_ctx, seen, free);
            }
        }
        Expr::StringSplit(op) => {
            collect_free_in_expr(&op.string, locals, outer_ctx, seen, free);
            collect_free_in_expr(&op.delimiter, locals, outer_ctx, seen, free);
        }
        Expr::ConcatBuild(op) => {
            collect_free_in_expr(&op.base, locals, outer_ctx, seen, free);
            for item in &op.items { collect_free_in_expr(item, locals, outer_ctx, seen, free); }
        }
        Expr::NumericCast(op) => collect_free_in_expr(&op.expr, locals, outer_ctx, seen, free),
        Expr::CollectionSortAsc(op) | Expr::CollectionSortDesc(op) | Expr::CollectionSortCustom(op) => {
            collect_free_in_expr(&op.collection, locals, outer_ctx, seen, free);
            if let Some(ref cmp) = op.comparator {
                collect_free_in_expr(cmp, locals, outer_ctx, seen, free);
            }
        }
        Expr::DeepIndex(di) => {
            collect_free_in_expr(&di.array, locals, outer_ctx, seen, free);
            for step in &di.path.steps {
                collect_free_in_expr(&step.index, locals, outer_ctx, seen, free);
                if let Some(end) = &step.range_end { collect_free_in_expr(end, locals, outer_ctx, seen, free); }
            }
        }
        Expr::FlatExtract(fe) => {
            collect_free_in_expr(&fe.array, locals, outer_ctx, seen, free);
            for path in &fe.paths {
                for step in &path.steps {
                    collect_free_in_expr(&step.index, locals, outer_ctx, seen, free);
                    if let Some(end) = &step.range_end { collect_free_in_expr(end, locals, outer_ctx, seen, free); }
                }
            }
        }
        Expr::StructuredExtract(se) => {
            collect_free_in_expr(&se.array, locals, outer_ctx, seen, free);
            for group in &se.groups {
                for path in &group.paths {
                    for step in &path.steps {
                        collect_free_in_expr(&step.index, locals, outer_ctx, seen, free);
                        if let Some(end) = &step.range_end { collect_free_in_expr(end, locals, outer_ctx, seen, free); }
                    }
                }
            }
        }
        // A name read inside a string is captured like any other — a nested
        // lambda's `"m={m}"` used to print `{m}` (ZYTW-005, same walk here).
        Expr::Literal(lit) => {
            if let Literal::InterpolatedString(s) = &lit.value {
                for name in zymbol_semantic::interpolated_names(s) {
                    if !locals.contains(&name) && outer_ctx.register_map.contains_key(&name)
                        && seen.insert(name.clone()) {
                            free.push(name);
                        }
                }
            }
        }
        // Shell expressions have no capturable sub-expressions
        Expr::Execute(_) | Expr::BashExec(_) | Expr::TerminalSize(_) => {}
    }
}

fn collect_free_in_pattern(
    pattern: &zymbol_ast::Pattern,
    locals: &std::collections::HashSet<String>,
    outer_ctx: &FunctionCtx,
    seen: &mut std::collections::HashSet<String>,
    free: &mut Vec<String>,
) {
    match pattern {
        zymbol_ast::Pattern::Comparison(_, expr, _) => {
            collect_free_in_expr(expr, locals, outer_ctx, seen, free);
        }
        // Binds a name for its arm; reads none from outside.
        zymbol_ast::Pattern::ErrorKind(..) => {}
        zymbol_ast::Pattern::Ident(name, _) => {
            if !locals.contains(name) && outer_ctx.get_reg(name).is_ok() && !seen.contains(name) {
                seen.insert(name.clone());
                free.push(name.clone());
            }
        }
        zymbol_ast::Pattern::Range(lo, hi, _) => {
            collect_free_in_expr(lo, locals, outer_ctx, seen, free);
            collect_free_in_expr(hi, locals, outer_ctx, seen, free);
        }
        zymbol_ast::Pattern::List(pats, _) => {
            for p in pats {
                collect_free_in_pattern(p, locals, outer_ctx, seen, free);
            }
        }
        zymbol_ast::Pattern::Or(alternatives, _) => {
            for p in alternatives {
                collect_free_in_pattern(p, locals, outer_ctx, seen, free);
            }
        }
        zymbol_ast::Pattern::Literal(_, _) | zymbol_ast::Pattern::Wildcard(_) => {}
    }
}

fn collect_free_in_stmts(
    stmts: &[Statement],
    locals: &mut std::collections::HashSet<String>,
    outer_ctx: &FunctionCtx,
    seen: &mut std::collections::HashSet<String>,
    free: &mut Vec<String>,
) {
    for stmt in stmts {
        match stmt {
            Statement::Assignment(a) => {
                collect_free_in_expr(&a.value, locals, outer_ctx, seen, free);
                locals.insert(a.name.clone());
            }
            Statement::ConstDecl(c) => {
                collect_free_in_expr(&c.value, locals, outer_ctx, seen, free);
                locals.insert(c.name.clone());
            }
            Statement::Return(ret) => {
                if let Some(e) = &ret.value {
                    collect_free_in_expr(e, locals, outer_ctx, seen, free);
                }
            }
            Statement::Output(out) => {
                for e in &out.exprs {
                    collect_free_in_expr(e, locals, outer_ctx, seen, free);
                }
            }
            Statement::If(if_stmt) => {
                collect_free_in_expr(&if_stmt.condition, locals, outer_ctx, seen, free);
                let mut branch_locals = locals.clone();
                collect_free_in_stmts(&if_stmt.then_block.statements, &mut branch_locals, outer_ctx, seen, free);
                for elif in &if_stmt.else_if_branches {
                    collect_free_in_expr(&elif.condition, locals, outer_ctx, seen, free);
                    let mut branch_locals = locals.clone();
                    collect_free_in_stmts(&elif.block.statements, &mut branch_locals, outer_ctx, seen, free);
                }
                if let Some(else_block) = &if_stmt.else_block {
                    let mut branch_locals = locals.clone();
                    collect_free_in_stmts(&else_block.statements, &mut branch_locals, outer_ctx, seen, free);
                }
            }
            Statement::Loop(loop_stmt) => {
                if let Some(cond) = &loop_stmt.condition {
                    collect_free_in_expr(cond, locals, outer_ctx, seen, free);
                }
                if let Some(iterable) = &loop_stmt.iterable {
                    collect_free_in_expr(iterable, locals, outer_ctx, seen, free);
                }
                let mut loop_locals = locals.clone();
                if let Some(iter_var) = &loop_stmt.iterator_var {
                    loop_locals.insert(iter_var.clone());
                }
                collect_free_in_stmts(&loop_stmt.body.statements, &mut loop_locals, outer_ctx, seen, free);
            }
            Statement::Try(try_stmt) => {
                let mut try_locals = locals.clone();
                collect_free_in_stmts(&try_stmt.try_block.statements, &mut try_locals, outer_ctx, seen, free);
                for catch in &try_stmt.catch_clauses {
                    let mut catch_locals = locals.clone();
                    catch_locals.insert("_err".to_string());
                    collect_free_in_stmts(&catch.block.statements, &mut catch_locals, outer_ctx, seen, free);
                }
                if let Some(finally) = &try_stmt.finally_clause {
                    let mut finally_locals = locals.clone();
                    collect_free_in_stmts(&finally.block.statements, &mut finally_locals, outer_ctx, seen, free);
                }
            }
            Statement::Match(m) => {
                collect_free_in_expr(&m.scrutinee, locals, outer_ctx, seen, free);
                for case in &m.cases {
                    collect_free_in_pattern(&case.pattern, locals, outer_ctx, seen, free);
                    if let Some(v) = &case.value {
                        collect_free_in_expr(v, locals, outer_ctx, seen, free);
                    }
                    if let Some(block) = &case.block {
                        let mut branch_locals = locals.clone();
                        collect_free_in_stmts(&block.statements, &mut branch_locals, outer_ctx, seen, free);
                    }
                }
            }
            Statement::Expr(expr_stmt) => {
                collect_free_in_expr(&expr_stmt.expr, locals, outer_ctx, seen, free);
            }
            Statement::DestructureAssign(d) => {
                collect_free_in_expr(&d.value, locals, outer_ctx, seen, free);
            }
            // No sub-expressions to scan
            Statement::Newline(_) | Statement::Break(_) | Statement::Continue(_)
            | Statement::FunctionDecl(_) | Statement::LifetimeEnd(_)
            | Statement::Input(_) | Statement::CliArgsCapture(_)
            | Statement::SetNumeralMode { .. }
            | Statement::ClearScreen(_) | Statement::KeyInput(_) => {}

            Statement::Sleep(s) => collect_free_in_expr(&s.duration, locals, outer_ctx, seen, free),
            Statement::OutputPos(op) => {
                for expr in op.slots.iter().flatten() { collect_free_in_expr(expr, locals, outer_ctx, seen, free); }
                for item in &op.items { collect_free_in_expr(item, locals, outer_ctx, seen, free); }
            }
            Statement::TuiBlock(tb) => {
                collect_free_in_stmts(&tb.body.statements, locals, outer_ctx, seen, free);
            }
        }
    }
}

// ── Dead-code elimination (DCE) pass ─────────────────────────────────────────
// Forward reachability analysis: mark every instruction reachable from IP 0,
// remap jump targets, recalculate num_registers from surviving instructions.

fn eliminate_dead_code(
    instructions: Vec<Instruction>,
    src: Vec<SrcPos>,
    old_num_regs: u16,
    num_params: u16,
) -> (Vec<Instruction>, Vec<SrcPos>, u16) {
    let n = instructions.len();
    if n == 0 { return (instructions, src, old_num_regs); }

    // --- Pass 1: mark reachable instructions via BFS/DFS ---
    let mut reachable = vec![false; n];
    let mut worklist = vec![0usize];

    while let Some(ip) = worklist.pop() {
        if ip >= n || reachable[ip] { continue; }
        reachable[ip] = true;

        match &instructions[ip] {
            // Unconditional jumps: only one successor (the target)
            Instruction::Jump(target) => {
                worklist.push(*target as usize);
            }
            // Conditional jumps: fall-through AND target
            Instruction::JumpIf(_, target) | Instruction::JumpIfNot(_, target)
            | Instruction::JumpIfNotCond(_, target)
            | Instruction::RangeStep(_, _, _, _, target)
            | Instruction::IterStep(_, _, target) => {
                worklist.push(*target as usize);
                worklist.push(ip + 1);
            }
            // Match instructions: fall-through (no match) AND target (match)
            Instruction::MatchInt(_, _, target)
            | Instruction::MatchRange(_, _, _, target)
            | Instruction::MatchCharRange(_, _, _, target)
            | Instruction::MatchStr(_, _, target) => {
                worklist.push(*target as usize);
                worklist.push(ip + 1);
            }
            // Try/Finally control flow
            Instruction::TryBegin(target, _) => {
                worklist.push(*target as usize);
                worklist.push(ip + 1);
            }
            // Terminators: no successors
            Instruction::Return(_) | Instruction::TailCall(_, _) | Instruction::Halt => {}
            // All other instructions: fall-through only
            _ => { worklist.push(ip + 1); }
        }
    }

    // A `LoadUnit` right before the `Return` that ends the frame does nothing
    // the `Return` does not: the frame is let go entire in the same dispatch.
    // They are the auto-free of the last use (v0.0.8), and in a small function
    // they were most of what it ran — in `tak`, two of the five dispatches of
    // the base case (2026-10-17). Never the register being returned, and
    // never an output parameter's, which the auto-free does not touch.
    for i in (0..n).rev() {
        if let Instruction::LoadUnit(r) = &instructions[i] {
            let mut j = i + 1;
            while let Some(Instruction::LoadUnit(_)) = instructions.get(j) { j += 1; }
            if let Some(Instruction::Return(ret)) = instructions.get(j) {
                if ret != r {
                    reachable[i] = false;
                }
            }
        }
    }

    // Quick exit: if everything is reachable, skip transformation
    if reachable.iter().all(|&r| r) {
        return (instructions, src, old_num_regs);
    }

    // --- Pass 2: build old-IP → new-IP mapping ---
    // A dropped instruction maps to the next one kept, so a jump to it lands
    // where it would have fallen through.
    let mut ip_map = vec![0u32; n + 1];
    let mut new_ip = 0u32;
    for i in 0..n {
        ip_map[i] = new_ip;
        if reachable[i] { new_ip += 1; }
    }
    ip_map[n] = new_ip;

    // Helper: remap a label (old IP → new IP)
    let remap = |lbl: Label| -> Label { ip_map[lbl as usize] };

    // --- Pass 3: filter and remap jump targets ---
    let new_instructions: Vec<Instruction> = instructions
        .into_iter()
        .enumerate()
        .filter(|(i, _)| reachable[*i])
        .map(|(_, instr)| match instr {
            Instruction::Jump(t)               => Instruction::Jump(remap(t)),
            Instruction::JumpIf(r, t)          => Instruction::JumpIf(r, remap(t)),
            Instruction::JumpIfNot(r, t)       => Instruction::JumpIfNot(r, remap(t)),
            Instruction::JumpIfNotCond(r, t)   => Instruction::JumpIfNotCond(r, remap(t)),
            Instruction::RangeStep(c, e, s, f, t) => Instruction::RangeStep(c, e, s, f, remap(t)),
            Instruction::IterStep(i, n, t) => Instruction::IterStep(i, n, remap(t)),
            Instruction::MatchInt(r, v, t)     => Instruction::MatchInt(r, v, remap(t)),
            Instruction::MatchRange(r, lo, hi, t) => Instruction::MatchRange(r, lo, hi, remap(t)),
            Instruction::MatchCharRange(r, lo, hi, t) => Instruction::MatchCharRange(r, lo, hi, remap(t)),
            Instruction::MatchStr(r, s, t)     => Instruction::MatchStr(r, s, remap(t)),
            Instruction::TryBegin(t, r)        => Instruction::TryBegin(remap(t), r),
            other => other,
        })
        .collect();

    // The positions travel with the instructions they belong to — an entry
    // dropped here would shift every later line by one.
    let new_src: Vec<SrcPos> = src
        .into_iter()
        .enumerate()
        .filter(|(i, _)| reachable[*i])
        .map(|(_, p)| p)
        .collect();

    // --- Pass 4: recalculate num_registers from surviving instructions ---
    let max_reg = max_reg_used(&new_instructions);
    // Never fewer than the parameters: a call writes every argument into the
    // frame without a bounds check, and a parameter no instruction reads is
    // still written (ZYVM-030).
    let num_registers = max_reg.map(|r| r + 1).unwrap_or(0).max(old_num_regs.min(1)).max(num_params);

    (new_instructions, new_src, num_registers)
}

/// Return the (function_name, builtin_id) pairs for a known stdlib module path,
/// or None if the path is not a stdlib module.
///
/// Public so `zymbol_common::stdlib` — the export table the tooling reads — can
/// be tested against what the VM actually implements.
pub fn stdlib_builtin_entries(module_key: &str) -> Option<Vec<(&'static str, u16)>> {
    use zymbol_bytecode::builtins as B;
    match module_key {
        "std/math" => Some(vec![
            ("sqrt",    B::SQRT),
            ("exp",     B::EXP),
            ("ln",      B::LN),
            ("log",     B::LOG),
            ("pow",     B::POW),
            ("sin",     B::SIN),
            ("cos",     B::COS),
            ("tan",     B::TAN),
            ("asin",    B::ASIN),
            ("acos",    B::ACOS),
            ("atan",    B::ATAN),
            ("atan2",   B::ATAN2),
            ("tanh",    B::TANH),
            ("sinh",    B::SINH),
            ("cosh",    B::COSH),
            ("sigmoid", B::SIGMOID),
            ("abs",     B::ABS),
            ("max",     B::MAX),
            ("min",     B::MIN),
            ("floor",   B::FLOOR),
            ("ceil",    B::CEIL),
            ("round",   B::ROUND),
        ]),
        "std/random" => Some(vec![
            ("entero",   B::RAND_ENTERO),
            ("rango",    B::RAND_RANGO),
            ("peso_f64", B::RAND_PESO_F64),
            ("semilla",  B::RAND_SEMILLA),
        ]),
        "std/json" => Some(vec![
            ("decode",     B::JSON_DECODE),
            ("decode_map", B::JSON_DECODE_MAP),
            ("encode",     B::JSON_ENCODE),
        ]),
        "std/io" => Some(vec![
            ("read",   B::IO_READ),
            ("write",  B::IO_WRITE),
            ("append", B::IO_APPEND),
            ("exists", B::IO_EXISTS),
            ("delete", B::IO_DELETE),
            ("list",   B::IO_LIST),
            ("mkdir",  B::IO_MKDIR),
            ("read_bytes",  B::IO_READ_BYTES),
            ("write_bytes", B::IO_WRITE_BYTES),
            ("read_lines",    B::IO_READ_LINES),
            ("read_bytes_at", B::IO_READ_BYTES_AT),
        ]),
        "std/time" => Some(vec![
            ("now",    B::TIME_NOW),
            ("today",  B::TIME_TODAY),
            ("parts",  B::TIME_PARTS),
            ("of",     B::TIME_OF),
            ("format", B::TIME_FORMAT),
            ("add",    B::TIME_ADD),
            ("diff",   B::TIME_DIFF),
        ]),
        // Without the `http` feature: module-not-found, as for `std/db` below.
        #[cfg(feature = "http")]
        "std/net" => Some(vec![
            ("get",       B::NET_GET),
            ("post",      B::NET_POST),
            ("post_json", B::NET_POST_JSON),
            ("head",      B::NET_HEAD),
            ("timeout",   B::NET_TIMEOUT),
            ("request",   B::NET_REQUEST),
            ("request_bytes", B::NET_REQUEST_BYTES),
        ]),
        "std/mem" => Some(vec![
            ("available", B::MEM_AVAILABLE),
            ("reserve",   B::MEM_RESERVE),
            ("used",      B::MEM_USED),
            ("total",     B::MEM_TOTAL),
        ]),
        "std/proc" => Some(vec![
            ("start",       B::PROC_START),
            ("write",       B::PROC_WRITE),
            ("read",        B::PROC_READ),
            ("read_err",    B::PROC_READ_ERR),
            ("close_input", B::PROC_CLOSE_INPUT),
            ("wait",        B::PROC_WAIT),
            ("stop",        B::PROC_STOP),
        ]),
        "std/web" => Some(vec![
            ("listen",      B::WEB_LISTEN),
            ("next",        B::WEB_NEXT),
            ("reply",       B::WEB_REPLY),
            ("reply_json",  B::WEB_REPLY_JSON),
            ("reply_bytes", B::WEB_REPLY_BYTES),
            ("body_bytes",  B::WEB_BODY_BYTES),
            ("close",       B::WEB_CLOSE),
        ]),
        "std/bits" => Some(vec![
            ("and",     B::BITS_AND),
            ("or",      B::BITS_OR),
            ("xor",     B::BITS_XOR),
            ("shl",     B::BITS_SHL),
            ("shr",     B::BITS_SHR),
            ("not",     B::BITS_NOT),
            ("to_le",   B::BITS_TO_LE),
            ("to_be",   B::BITS_TO_BE),
            ("from_le", B::BITS_FROM_LE),
            ("from_be", B::BITS_FROM_BE),
            ("signed",  B::BITS_SIGNED),
        ]),
        "std/text" => Some(vec![
            ("upper", B::TEXT_UPPER),
            ("lower", B::TEXT_LOWER),
            ("fold",  B::TEXT_FOLD),
            ("graphemes", B::TEXT_GRAPHEMES),
            ("utf8",  B::TEXT_UTF8),
            ("from_utf8", B::TEXT_FROM_UTF8),
        ]),
        "std/term" => Some(vec![
            ("width",     B::TERM_WIDTH),
            ("pad_left",  B::TERM_PAD_LEFT),
            ("pad_right", B::TERM_PAD_RIGHT),
            ("center",    B::TERM_CENTER),
            ("truncate",  B::TERM_TRUNCATE),
        ]),
        // Without the `db` feature this falls through to `None` → module-not-found
        // at `<# std/db`, matching the tree-walker (see zymbol-interpreter stdlib).
        #[cfg(feature = "db")]
        "std/db" => Some(vec![
            ("connect",      B::DB_CONNECT),
            ("disconnect",   B::DB_DISCONNECT),
            ("exec",         B::DB_EXEC),
            ("query",        B::DB_QUERY),
            ("query_one",    B::DB_QUERY_ONE),
            ("query_value",  B::DB_QUERY_VALUE),
            ("tx",           B::DB_TX),
            ("begin",        B::DB_BEGIN),
            ("commit",       B::DB_COMMIT),
            ("rollback",     B::DB_ROLLBACK),
            ("savepoint",    B::DB_SAVEPOINT),
            ("release",      B::DB_RELEASE),
            ("rollback_to",  B::DB_ROLLBACK_TO),
            ("exec_script",  B::DB_EXEC_SCRIPT),
            ("table_exists", B::DB_TABLE_EXISTS),
        ]),
        _ => None,
    }
}

/// Return the highest register index referenced in `instructions`, if any.
/// Whether the code an expression compiles to ENDS with the one instruction
/// that writes its value, with no jump that lands after it: true for the
/// shapes whose last step is their own operator — a literal, arithmetic or a
/// comparison (not `&&`/`||`, which branch), a read by index or by name, a
/// length, a slice. A conditional, a match or a `??` end in jumps.
fn ends_in_one_instruction(e: &Expr) -> bool {
    match e.unwrap_group() {
        Expr::Literal(_) => true,
        Expr::Binary(b) => !matches!(b.op, BinaryOp::And | BinaryOp::Or | BinaryOp::Pipe
            | BinaryOp::Comma | BinaryOp::Range | BinaryOp::Concat),
        Expr::Unary(_) => true,
        Expr::Index(_) => true,
        Expr::MemberAccess(ma) => !ma.is_module_access,
        Expr::CollectionLength(_) => true,
        Expr::CollectionSlice(_) => true,
        _ => false,
    }
}

/// Whether `ins` puts what it reads out of a collection over the collection,
/// as `FunctionCtx::dst_over` has it.
fn reads_what_it_writes(ins: &Instruction) -> bool {
    use Instruction as I;
    matches!(ins, I::ArrayGet(d, a, _) | I::NamedTupleGet(d, a, _) | I::ArrayLen(d, a) | I::StrLen(d, a)
        | I::ArraySlice(d, a, _) | I::ArraySliceCount(d, a, _) | I::StrSlice(d, a, _) | I::StrSliceCount(d, a, _)
        | I::CmpEq(d, a, _) | I::CmpNe(d, a, _) | I::CmpEqImm(d, a, _) | I::CmpNeImm(d, a, _) if d == a)
}

/// The register into which `ins` puts a value that may be, or hold, a collection
/// somebody else has too.
fn takes_a_value(ins: &Instruction) -> Option<Reg> {
    use Instruction as I;
    match ins {
        I::CopyReg(d, _) | I::MoveReg(d, _) | I::LoadGlobal(d, _) | I::ArrayGet(d, _, _) | I::NamedTupleGet(d, _, _)
        | I::IterOver(d, _) | I::IterNext(d, _, _) | I::IterNextPair(d, _, _) | I::HofItems(d, _, _, _)
        | I::ArraySlice(d, _, _) | I::ArraySliceCount(d, _, _) | I::MakeTuple(d, _) | I::MakeNamedTuple(d, _, _)
        | I::NewArray(d) | I::Call(d, _, _) | I::CallDynamic(d, _, _) | I::CallBuiltin(d, _, _) => Some(*d),
        _ => None,
    }
}

/// Make `ins` write `to` where it writes `from`, if it is one of the
/// instructions that read every operand before writing their destination —
/// which each of these arms of the VM does (`wreg!` last). Anything else is
/// left alone and the caller copies.
fn retarget_dst(ins: &mut Instruction, from: Reg, to: Reg) -> bool {
    use Instruction as I;
    let d = match ins {
        I::LoadInt(d, _) | I::LoadFloat(d, _) | I::LoadBool(d, _) | I::LoadStr(d, _)
        | I::LoadChar(d, _) | I::LoadUnit(d)
        | I::AddInt(d, _, _) | I::SubInt(d, _, _) | I::MulInt(d, _, _) | I::DivInt(d, _, _)
        | I::ModInt(d, _, _) | I::PowInt(d, _, _) | I::NegInt(d, _)
        | I::AddIntImm(d, _, _) | I::SubIntImm(d, _, _) | I::MulIntImm(d, _, _)
        | I::CmpEqImm(d, _, _) | I::CmpNeImm(d, _, _) | I::CmpLtImm(d, _, _)
        | I::CmpLeImm(d, _, _) | I::CmpGtImm(d, _, _) | I::CmpGeImm(d, _, _)
        | I::AddFloat(d, _, _) | I::SubFloat(d, _, _) | I::MulFloat(d, _, _)
        | I::DivFloat(d, _, _) | I::PowFloat(d, _, _) | I::NegFloat(d, _)
        | I::CmpEq(d, _, _) | I::CmpNe(d, _, _) | I::CmpLt(d, _, _) | I::CmpLe(d, _, _)
        | I::CmpGt(d, _, _) | I::CmpGe(d, _, _) | I::Not(d, _)
        | I::StrLen(d, _) | I::StrSlice(d, _, _) | I::StrSliceCount(d, _, _)
        | I::ArrayGet(d, _, _) | I::ArrayLen(d, _) | I::ArraySlice(d, _, _)
        | I::ArraySliceCount(d, _, _) | I::NamedTupleGet(d, _, _) => d,
        _ => return false,
    };
    if *d != from {
        return false;
    }
    *d = to;
    true
}

fn max_reg_used(instructions: &[Instruction]) -> Option<u16> {
    let mut max: Option<u16> = None;
    let mut upd = |r: u16| { max = Some(max.map_or(r, |m: u16| m.max(r))); };
    for instr in instructions {
        match instr {
            Instruction::LoadInt(r, _) | Instruction::LoadFloat(r, _)
            | Instruction::LoadBool(r, _) | Instruction::LoadStr(r, _)
            | Instruction::LoadChar(r, _) | Instruction::LoadUnit(r)
            | Instruction::MakeFunc(r, _)
            | Instruction::MakeLambda(r, _) => upd(*r),
            Instruction::CopyReg(d, s) | Instruction::MoveReg(d, s) => { upd(*d); upd(*s); }
            Instruction::AddInt(d, a, b) | Instruction::SubInt(d, a, b)
            | Instruction::MulInt(d, a, b) | Instruction::DivInt(d, a, b)
            | Instruction::ModInt(d, a, b) | Instruction::PowInt(d, a, b) => { upd(*d); upd(*a); upd(*b); }
            Instruction::NegInt(d, s) => { upd(*d); upd(*s); }
            Instruction::AddFloat(d, a, b) | Instruction::SubFloat(d, a, b)
            | Instruction::MulFloat(d, a, b) | Instruction::DivFloat(d, a, b)
            | Instruction::PowFloat(d, a, b) => { upd(*d); upd(*a); upd(*b); }
            Instruction::NegFloat(d, s) | Instruction::IntToFloat(d, s)
            | Instruction::FloatToIntRound(d, s) | Instruction::FloatToIntTrunc(d, s)
            | Instruction::IntToChar(d, s) => { upd(*d); upd(*s); }
            Instruction::CmpEq(d, a, b) | Instruction::CmpNe(d, a, b)
            | Instruction::CmpLt(d, a, b) | Instruction::CmpLe(d, a, b)
            | Instruction::CmpGt(d, a, b) | Instruction::CmpGe(d, a, b) => { upd(*d); upd(*a); upd(*b); }
            Instruction::AddIntImm(d, s, _) | Instruction::SubIntImm(d, s, _)
            | Instruction::MulIntImm(d, s, _) => { upd(*d); upd(*s); }
            Instruction::CmpEqImm(d, s, _) | Instruction::CmpNeImm(d, s, _)
            | Instruction::CmpLtImm(d, s, _) | Instruction::CmpLeImm(d, s, _)
            | Instruction::CmpGtImm(d, s, _) | Instruction::CmpGeImm(d, s, _) => { upd(*d); upd(*s); }
            Instruction::Not(d, s) | Instruction::Pos(d, s) | Instruction::IsInt(d, s)
            | Instruction::AsLoopCond(d, s) => { upd(*d); upd(*s); }
            Instruction::And(d, a, b) | Instruction::Or(d, a, b) => { upd(*d); upd(*a); upd(*b); }
            Instruction::Return(r) | Instruction::Print(r)
            | Instruction::JumpIf(r, _) | Instruction::JumpIfNot(r, _)
            | Instruction::JumpIfNotCond(r, _) => upd(*r),
            Instruction::RangeStep(c, e, s, f, _) => { upd(*c); upd(*e); upd(*s); upd(*f); }
            Instruction::IterStep(i, n, _) => { upd(*i); upd(*n); }
            Instruction::MatchInt(r, _, _) | Instruction::MatchRange(r, _, _, _)
            | Instruction::MatchCharRange(r, _, _, _)
            | Instruction::MatchStr(r, _, _) | Instruction::MatchBool(r, _, _) => upd(*r),
            Instruction::Call(d, _, args) => { upd(*d); for &a in args { upd(a); } }
            Instruction::TailCall(_, args) => { for &a in args { upd(a); } }
            Instruction::CallDynamic(d, f, args) => { upd(*d); upd(*f); for &a in args { upd(a); } }
            Instruction::HofItems(d, c, f, _) | Instruction::HofRebuild(d, c, f) => { upd(*d); upd(*c); upd(*f); }
            Instruction::HofNext(_, a, b, c, d, e, f) => { upd(*a); upd(*b); upd(*c); upd(*d); upd(*e); upd(*f); }
            Instruction::MakeClosure(d, _, caps) => { upd(*d); for &c in caps { upd(c); } }
            Instruction::NewArray(d) => upd(*d),
            Instruction::ArrayPush(a, e) => { upd(*a); upd(*e); }
            Instruction::ArrayGet(d, a, i) | Instruction::ArraySet(d, a, i)
            | Instruction::DeepSet(d, a, i) => { upd(*d); upd(*a); upd(*i); }
            Instruction::DeepSetInPlace(d, a, i, _) => { upd(*d); upd(*a); upd(*i); }
            Instruction::SetOne(d, a, i) | Instruction::SetOneInPlace(d, a, i, _) | Instruction::DetachAt(d, a, i, _) => { upd(*d); upd(*a); upd(*i); }
            Instruction::AssertMutable(r, _) => { upd(*r); }
            Instruction::DestructureRest(d, s, _, _) => { upd(*d); upd(*s); }
            Instruction::DestructureTail(d, s, _, _, _) => { upd(*d); upd(*s); }
            Instruction::ArrayRemove(d, a) | Instruction::ArrayRemoveValue(d, a)
            | Instruction::ArrayRemoveAll(d, a) | Instruction::ArrayRemoveRange(d, a)
            | Instruction::ArrayRemoveCount(d, a) => { upd(*d); upd(*a); }
            Instruction::ArrayInsert(d, i, v) => { upd(*d); upd(*i); upd(*v); }
            Instruction::ArrayLen(d, a) | Instruction::ArrayContains(d, a, _)
            | Instruction::ArraySlice(d, a, _)
            | Instruction::ArraySliceCount(d, a, _)
            | Instruction::StrSliceCount(d, a, _) => { upd(*d); upd(*a); }
            Instruction::DestructureCheck(s, _) | Instruction::LoopStepCheck(s)
            | Instruction::CallableCheck(s, _)
            | Instruction::CallableCheckNamed(s, _)
            | Instruction::NavRangeCheck(s)
            | Instruction::OutputSlotCheck(s, _) | Instruction::DestroyLocal(s, _)
            | Instruction::CheckAlive(s, _) | Instruction::Revive(s) => upd(*s),
            Instruction::LoopBoundsCheck(a, b) | Instruction::NavStepCheck(a, b) => { upd(*a); upd(*b); }
            Instruction::DestructureAbsorb(d, s, _) => { upd(*d); upd(*s); }
            Instruction::ArraySort(d, a, _, f) => { upd(*d); upd(*a); if *f != u16::MAX { upd(*f); } }
            Instruction::StrSplitCount(d, s, p) => { upd(*d); upd(*s); upd(*p); }
            Instruction::StrSplitMap(d, s, p, f) | Instruction::StrSplitFilter(d, s, p, f) => { upd(*d); upd(*s); upd(*p); upd(*f); }
            Instruction::StrSplitReduce(d, s, p, i, f) => { upd(*d); upd(*s); upd(*p); upd(*i); upd(*f); }
            Instruction::StrLen(d, s) | Instruction::IterOver(d, s) => { upd(*d); upd(*s); }
            Instruction::StrRepeat(d, s, n) => { upd(*d); upd(*s); upd(*n); }
            Instruction::StrSplit(d, s, p) | Instruction::StrContains(d, s, p)
            | Instruction::StrSlice(d, s, p) | Instruction::StrFindPos(d, s, p)
            | Instruction::ConcatStr(d, s, p) | Instruction::IterNext(d, s, p) | Instruction::IterNextPair(d, s, p) => { upd(*d); upd(*s); upd(*p); }
            Instruction::AssertAppend(d, e) => { upd(*d); upd(*e); }
            Instruction::ConcatBuild(d, b, items) => { upd(*d); upd(*b); for &i in items { upd(i); } }
            Instruction::StrInsert(d, s, p, t) | Instruction::StrRemove(d, s, p, t)
            | Instruction::StrReplace(d, s, p, t) => { upd(*d); upd(*s); upd(*p); upd(*t); }
            Instruction::StrReplaceN(d, s, p, r, n) => { upd(*d); upd(*s); upd(*p); upd(*r); upd(*n); }
            Instruction::MakeTuple(d, elems) => { upd(*d); for &e in elems { upd(e); } }
            Instruction::MakeNamedTuple(d, _, fields) => { upd(*d); for &f in fields { upd(f); } }
            Instruction::NamedTupleGet(d, t, _) => { upd(*d); upd(*t); }
            Instruction::RequireDict(t) => { upd(*t); }
            Instruction::RequireBool(t, _) => { upd(*t); }
            Instruction::BashExec(d, _) | Instruction::BuildStr(d, _)
            | Instruction::Execute(d, _) => upd(*d),
            Instruction::FmtThousandsDyn(d, s, _, p) | Instruction::FmtScientificDyn(d, s, _, p) => {
                upd(*d); upd(*s); upd(*p);
            }
            Instruction::RoundFloatDyn(d, s, p) | Instruction::TruncFloatDyn(d, s, p) => {
                upd(*d); upd(*s); upd(*p);
            }
            Instruction::FmtThousands(d, s, _, _) | Instruction::FmtScientific(d, s, _, _)
            | Instruction::NumericEval(d, s) | Instruction::TypeOf(d, s)
            | Instruction::IsError(d, s) | Instruction::IsArray(d, s)
            | Instruction::MakeError(d, _, s)
            | Instruction::ErrorKindIs(d, s, _) | Instruction::ErrorMessage(d, s)
            | Instruction::BaseConvert(d, s, _) => { upd(*d); upd(*s); }
            Instruction::RoundFloat(d, s, _) | Instruction::TruncFloat(d, s, _) => { upd(*d); upd(*s); }
            Instruction::LoadErrorKind(d) => upd(*d),
            Instruction::TryBegin(_, r) | Instruction::TryEnd(r)
            | Instruction::TryHandled(r) | Instruction::TryRethrow(r) => upd(*r),
            Instruction::TryCause(c, s, g) => { upd(*c); upd(*s); upd(*g); }
            Instruction::TryLand(s, e) => { upd(*s); upd(*e); }
            Instruction::LoadGlobal(d, _) => upd(*d),
            Instruction::StoreGlobal(_, s) => upd(*s),
            Instruction::DetachGlobal(_, r) => upd(*r),
            // Two globals and no register: nothing to count.
            Instruction::DestroyGlobal(_, _) => {}
            Instruction::Sleep(r) | Instruction::QueryTerminalSize(r)
            | Instruction::ReadKey(r, _) | Instruction::ShowCursor(r) => upd(*r),
            Instruction::ReadKeyMods(k, m, _) => { upd(*k); upd(*m); }
            Instruction::ReadLine(d, prompt_r, _) => {
                upd(*d);
                if let Some(r) = prompt_r { upd(*r); }
            }
            Instruction::PrintAt(r_pos, items) => {
                upd(*r_pos);
                for &r in items { upd(r); }
            }
            // No-register instructions
            Instruction::SetupOutputWriteback(_) | Instruction::RaiseError(_)
            | Instruction::Jump(_) | Instruction::Halt | Instruction::PrintNewline
            | Instruction::SetNumeralMode(_)
            | Instruction::ClearScreen | Instruction::EnterTui | Instruction::ExitTui => {}
            Instruction::LoadCliArgs(dst) => upd(*dst),
            Instruction::HotInit(dst, born, _) => { upd(*dst); upd(*born); }
            Instruction::HotCheck(born, _) => upd(*born),
            Instruction::CallBuiltin(dst, _, args) => { upd(*dst); for &r in args { upd(r); } }
        }
    }
    max
}
