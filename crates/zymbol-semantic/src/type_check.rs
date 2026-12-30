//! Type Checking for Zymbol-Lang
//!
//! Provides type inference and validation for expressions and statements.
//! Uses a multi-pass approach:
//! 1. First pass: collect function declarations
//! 2. Second pass: infer parameter types from usage
//! 3. Third pass: type check statements and expressions

use std::collections::{HashMap, HashSet};
use zymbol_ast::{
    Block, CastKind, DestructureItem, DestructurePattern, Expr, FunctionDecl, HotAnchor, HotNames, Precision,
    PrecisionOp, Program, Statement,
};
use zymbol_common::{BinaryOp, Literal, UnaryOp};
use zymbol_error::Diagnostic;
use zymbol_span::Span;

/// Represents a Zymbol type
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ZymbolType {
    /// Integer type
    Int,
    /// Float type
    Float,
    /// String type
    String,
    /// Character type
    Char,
    /// Boolean type
    Bool,
    /// Array of a specific element type
    Array(Box<ZymbolType>),
    /// Tuple of types
    Tuple(Vec<ZymbolType>),
    /// Named tuple with field names and types
    NamedTuple(Vec<(String, ZymbolType)>),
    /// Function type (params -> return)
    Function(Vec<ZymbolType>, Box<ZymbolType>),
    /// Unit type (no value)
    Unit,
    /// Error type (for error values)
    Error,
    /// Numeric but undetermined — Int or Float, not yet known.
    ///
    /// This is what "used in arithmetic" tells us about an untyped parameter.
    /// Resolving that to Float asserted more than was known and produced false
    /// positives (an index computed from parameters was rejected as Float);
    /// resolving it to Unknown threw away too much and lost real diagnostics
    /// (passing a String to a function that adds to its parameter).
    Number,
    /// Unknown type (for inference)
    Unknown,
    /// Any type (for polymorphic operations)
    Any,
}

/// The name of the CONSULTING `$` operator this expression is, or `None`.
///
/// The two halves of the family are in COLLECTIONS.md § 1: the editing half
/// modifies when its result is discarded (decision 12), and the consulting half
/// always builds, so discarding it is dead code (decision 19). This is the
/// consulting half, and the reason it is a list rather than a negation: a new
/// operator has to be classified deliberately, not fall into a default.
fn consulting_op_name(expr: &Expr) -> Option<&'static str> {
    Some(match expr {
        Expr::CollectionLength(_) => "$#",
        Expr::CollectionContains(_) => "$?",
        Expr::CollectionFindAll(_) => "$??",
        Expr::CollectionSlice(_) => "$[..]",
        Expr::CollectionMap(_) => "$>",
        Expr::CollectionFilter(_) => "$|",
        Expr::CollectionReduce(_) => "$<",
        Expr::StringSplit(_) => "$/",
        Expr::StringRepeat(_) => "$*",
        Expr::StringReplace(_) => "$~~",
        _ => return None,
    })
}

/// The operator of a statement that computes a value out of names and
/// literals alone and throws it away: `x > 1`, `a + b * 2`.
///
/// Decided on 2026-09-26 (ZYJS-035): such a statement is valid and warns, the
/// way a bare `x` already did. zyjs refused `x > 1` and split `x + 1` in two,
/// while both Rust engines accepted it in silence.
///
/// Only arithmetic, comparison and logic over names, literals and parentheses.
/// A call anywhere inside may be there for its effect, and a `|>` is a call.
fn pure_statement_op(expr: &Expr) -> Option<BinaryOp> {
    fn pure(e: &Expr) -> bool {
        match e {
            Expr::Literal(_) | Expr::Identifier(_) => true,
            Expr::Group(g) => pure(&g.expr),
            Expr::Unary(u) => pure(&u.operand),
            Expr::Binary(b) => pure_op(b.op) && pure(&b.left) && pure(&b.right),
            _ => false,
        }
    }
    fn pure_op(op: BinaryOp) -> bool {
        op.is_arithmetic() || op.is_comparison() || matches!(op, BinaryOp::And | BinaryOp::Or)
    }
    match expr {
        Expr::Binary(b) if pure(expr) => Some(b.op),
        _ => None,
    }
}


/// The name a read is ultimately about, when the `°` marker sits on it.
///
/// `°acc`, `°acc[1]`, `°acc[1>2]`, `°acc$[1..2]` are all one name with the
/// marker on it and something done to it afterwards.
fn hot_base_ident(expr: &Expr) -> Option<&zymbol_ast::IdentifierExpr> {
    match expr {
        Expr::Identifier(id) => Some(id),
        Expr::Index(i) => hot_base_ident(&i.array),
        Expr::DeepIndex(d) => hot_base_ident(&d.array),
        Expr::CollectionSlice(c) => hot_base_ident(&c.collection),
        Expr::Group(g) => hot_base_ident(&g.expr),
        _ => None,
    }
}

impl ZymbolType {
    /// True when nothing in this type is `Any` or `Unknown`, at any depth.
    ///
    /// Compatibility treats an undetermined type as matching everything, which
    /// is right for refusing (no false errors) and wrong for asserting: a
    /// statement about what a value *is* needs every part of its type decided.
    pub fn is_determined(&self) -> bool {
        match self {
            ZymbolType::Any | ZymbolType::Unknown => false,
            ZymbolType::Array(t) => t.is_determined(),
            ZymbolType::Tuple(ts) => ts.iter().all(|t| t.is_determined()),
            ZymbolType::NamedTuple(fs) => fs.iter().all(|(_, t)| t.is_determined()),
            ZymbolType::Function(ps, r) => ps.iter().all(|t| t.is_determined()) && r.is_determined(),
            _ => true,
        }
    }

    /// Get a human-readable name for this type
    pub fn name(&self) -> String {
        match self {
            ZymbolType::Int => "Int".to_string(),
            ZymbolType::Float => "Float".to_string(),
            ZymbolType::String => "String".to_string(),
            ZymbolType::Char => "Char".to_string(),
            ZymbolType::Bool => "Bool".to_string(),
            ZymbolType::Array(elem) => format!("[{}]", elem.name()),
            ZymbolType::Tuple(elems) => {
                let names: Vec<String> = elems.iter().map(|e| e.name()).collect();
                format!("({})", names.join(", "))
            }
            ZymbolType::NamedTuple(fields) => {
                // `#(k: Int)`, as a dictionary is written and as every runtime
                // message names it (GLB-033, decided 2026-09-16). It used to be
                // `(k: Int)`, which reads like a positional tuple with labels.
                let names: Vec<String> = fields.iter()
                    .map(|(n, t)| format!("{}: {}", n, t.name()))
                    .collect();
                format!("#({})", names.join(", "))
            }
            ZymbolType::Function(params, ret) => {
                let param_names: Vec<String> = params.iter().map(|p| p.name()).collect();
                format!("({}) -> {}", param_names.join(", "), ret.name())
            }
            ZymbolType::Unit => "Unit".to_string(),
            ZymbolType::Error => "Error".to_string(),
            ZymbolType::Number => "Number".to_string(),
            ZymbolType::Unknown => "?".to_string(),
            ZymbolType::Any => "Any".to_string(),
        }
    }

    /// Check if this type is numeric (Int, Float, or undetermined numeric)
    pub fn is_numeric(&self) -> bool {
        matches!(self, ZymbolType::Int | ZymbolType::Float | ZymbolType::Number)
    }

    /// Check if two types are compatible for assignment — whether a
    /// reassignment is a change of type worth a warning.
    ///
    /// It is the relation an argument and an array element are checked with,
    /// `types_compatible_static`, at every depth: cannot-tell and `Any` fit
    /// anything, Int and Float fit each other and Number fits either, and an
    /// array, a tuple, a dictionary or a function fits part by part. The two
    /// were separate relations, and this one compared a collection whole:
    /// `t = (1, 2)` then `t = (1, 2.5)` was a change while `x = 1` then
    /// `x = 2.5` was not, and `x = [1]` then `x = [1.5]` warned although
    /// `[1, 2.5]` is one array to all three engines (GLB-104, decided
    /// 2026-10-07; the empty array was GLB-093, the function GLB-100). Unit is
    /// decided by the caller: a change to or from Unit is not one (GLB-043).
    pub fn is_compatible_with(&self, other: &ZymbolType) -> bool {
        TypeChecker::types_compatible_static(self, other)
    }
}

/// What a bracket means on a given receiver.
///
/// Two operations share one sign: `arr[3]` reaches a position and `d["k"]`
/// reaches a key. They are told apart by the receiver, never by the index.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum IndexKind {
    /// Array, string or positional tuple — the index is an Int.
    Position,
    /// Dictionary — the index is a String key.
    Key,
}

/// Type constraint for inference
#[derive(Debug, Clone, PartialEq)]
pub enum TypeConstraint {
    /// Must be this exact type
    Exact(ZymbolType),
    /// Must be numeric (Int or Float)
    Numeric,
    /// Must be boolean
    Boolean,
    /// Must be compatible with another type
    CompatibleWith(ZymbolType),
    /// No constraint yet
    Unconstrained,
}

impl TypeConstraint {
    /// Unify two constraints into one
    fn unify(&self, other: &TypeConstraint) -> TypeConstraint {
        match (self, other) {
            (TypeConstraint::Exact(t), _) => TypeConstraint::Exact(t.clone()),
            (_, TypeConstraint::Exact(t)) => TypeConstraint::Exact(t.clone()),
            (TypeConstraint::Numeric, TypeConstraint::CompatibleWith(ZymbolType::Int)) |
            (TypeConstraint::CompatibleWith(ZymbolType::Int), TypeConstraint::Numeric) => {
                TypeConstraint::Exact(ZymbolType::Int)
            }
            (TypeConstraint::Numeric, TypeConstraint::CompatibleWith(ZymbolType::Float)) |
            (TypeConstraint::CompatibleWith(ZymbolType::Float), TypeConstraint::Numeric) => {
                TypeConstraint::Exact(ZymbolType::Float)
            }
            (TypeConstraint::Numeric, _) | (_, TypeConstraint::Numeric) => TypeConstraint::Numeric,
            (TypeConstraint::Boolean, _) | (_, TypeConstraint::Boolean) => TypeConstraint::Boolean,
            (TypeConstraint::CompatibleWith(t), _) => TypeConstraint::CompatibleWith(t.clone()),
            (_, TypeConstraint::CompatibleWith(t)) => TypeConstraint::CompatibleWith(t.clone()),
            (TypeConstraint::Unconstrained, TypeConstraint::Unconstrained) => TypeConstraint::Unconstrained,
        }
    }

    /// Convert constraint to a concrete type
    fn to_type(&self) -> ZymbolType {
        match self {
            TypeConstraint::Exact(t) => t.clone(),
            // "Used in arithmetic" says the parameter is a number; it does not
            // say which. Float asserted more than was known — `arr[(r-1)*n+c]`
            // was rejected as "index must be Int, got Float" though every
            // operand is an integer at runtime — while Unknown would have
            // thrown away the fact that it is numeric at all.
            TypeConstraint::Numeric => ZymbolType::Number,
            TypeConstraint::Boolean => ZymbolType::Bool,
            TypeConstraint::CompatibleWith(t) => t.clone(),
            TypeConstraint::Unconstrained => ZymbolType::Any,
        }
    }
}

/// What a path through a function's body requires of its parameters: the
/// constraints it collected, per parameter (GLB-101).
pub type PathConstraints = HashMap<String, Vec<TypeConstraint>>;

/// The paths through a piece of a function's body: what the paths that return
/// in it all require, and what the paths that go on to what follows all
/// require. `None` when there is no such path.
struct ConstraintPaths {
    returned: Option<PathConstraints>,
    falls: Option<PathConstraints>,
}

impl ConstraintPaths {
    /// One path, going on to what follows.
    fn through(at: PathConstraints) -> Self {
        ConstraintPaths { returned: None, falls: Some(at) }
    }

    /// The same paths, with what they required replaced by `at`: the shape of
    /// a block the collector does not read, which still says where its paths
    /// end.
    fn requiring(self, at: &PathConstraints) -> Self {
        ConstraintPaths {
            returned: self.returned.map(|_| at.clone()),
            falls: self.falls.map(|_| at.clone()),
        }
    }
}

/// What two sets of paths both require. `None` is "no path", which requires
/// nothing of the other.
fn meet_paths(a: Option<PathConstraints>, b: Option<PathConstraints>) -> Option<PathConstraints> {
    match (a, b) {
        (None, other) | (other, None) => other,
        (Some(a), Some(b)) => Some(
            a.into_iter()
                .filter_map(|(name, cs)| {
                    let theirs = b.get(&name)?;
                    let both: Vec<TypeConstraint> =
                        cs.into_iter().filter(|c| theirs.contains(c)).collect();
                    (!both.is_empty()).then_some((name, both))
                })
                .collect(),
        ),
    }
}

/// One path going on: what it required so far, and what it requires now.
fn join_paths(mut path: PathConstraints, more: PathConstraints) -> PathConstraints {
    for (name, cs) in more {
        path.entry(name).or_default().extend(cs);
    }
    path
}

/// Type environment for tracking variable types
#[derive(Debug, Clone)]
pub struct TypeEnv {
    /// Variable types by scope level
    scopes: Vec<HashMap<String, ZymbolType>>,
    /// Function signatures
    functions: HashMap<String, (Vec<ZymbolType>, ZymbolType)>,
    /// Constants (immutable)
    constants: HashMap<String, ZymbolType>,
    /// Parameter constraints during inference (param_name -> constraints)
    param_constraints: HashMap<String, Vec<TypeConstraint>>,
    /// The last type each variable held that was not Unit, scope by scope in
    /// step with `scopes`. `##_` is the absence of a value and does not change
    /// a variable's type (GLB-043, decided 2026-09-25): `x = 1`, `x = ##_`,
    /// `x = "a"` is still a change from Int, while `scopes` keeps saying Unit
    /// for every check that asks what `x` holds right now.
    real_types: Vec<HashMap<String, ZymbolType>>,
    /// Constants whose value is written in the source as an integer — `A := 1`,
    /// `B := -3` — so a range bounded by them has a direction anyone can read.
    literal_int_consts: HashSet<String>,
}

impl TypeEnv {
    /// Create a new empty type environment
    pub fn new() -> Self {
        Self {
            scopes: vec![HashMap::new()],
            functions: HashMap::new(),
            constants: HashMap::new(),
            param_constraints: HashMap::new(),
            real_types: vec![HashMap::new()],
            literal_int_consts: HashSet::new(),
        }
    }

    /// Clear parameter constraints (used between inference passes)
    pub fn clear_param_constraints(&mut self) {
        self.param_constraints.clear();
    }

    /// The constraints collected so far, taken out — so the ones a single
    /// statement adds can be read apart from the rest (GLB-101).
    pub fn take_param_constraints(&mut self) -> PathConstraints {
        std::mem::take(&mut self.param_constraints)
    }

    /// Put a set of constraints in place of the ones collected.
    pub fn set_param_constraints(&mut self, constraints: PathConstraints) {
        self.param_constraints = constraints;
    }

    /// Add a constraint for a parameter
    pub fn add_param_constraint(&mut self, name: &str, constraint: TypeConstraint) {
        self.param_constraints
            .entry(name.to_string())
            .or_default()
            .push(constraint);
    }

    /// Get the unified type for a parameter based on all constraints
    pub fn resolve_param_type(&self, name: &str) -> ZymbolType {
        if let Some(constraints) = self.param_constraints.get(name) {
            if constraints.is_empty() {
                return ZymbolType::Any;
            }
            let mut unified = constraints[0].clone();
            for constraint in &constraints[1..] {
                unified = unified.unify(constraint);
            }
            unified.to_type()
        } else {
            ZymbolType::Any
        }
    }

    /// Enter a new scope
    pub fn enter_scope(&mut self) {
        self.scopes.push(HashMap::new());
        self.real_types.push(HashMap::new());
    }

    /// Exit the current scope
    pub fn exit_scope(&mut self) {
        if self.scopes.len() > 1 {
            self.scopes.pop();
            self.real_types.pop();
        }
    }

    /// An integer written in the source, or `-` one.
    pub fn is_int_literal(e: &Expr) -> bool {
        match e.unwrap_group() {
            Expr::Literal(lit) => matches!(lit.value, zymbol_common::Literal::Int(_)),
            Expr::Unary(u) => matches!(u.op, UnaryOp::Neg | UnaryOp::Pos)
                && matches!(u.operand.unwrap_group(),
                            Expr::Literal(lit) if matches!(lit.value, zymbol_common::Literal::Int(_))),
            _ => false,
        }
    }

    /// Record that constant `name` was declared with an integer written in the
    /// source.
    pub fn note_literal_int_const(&mut self, name: &str) {
        self.literal_int_consts.insert(name.to_string());
    }

    /// A range bound whose value is read off the source: an integer written
    /// there, or a constant declared with one (decided 2026-09-25). A variable,
    /// or a constant computed from an expression, is not.
    pub fn is_known_int_bound(&self, e: &Expr) -> bool {
        if Self::is_int_literal(e) {
            return true;
        }
        matches!(e.unwrap_group(), Expr::Identifier(id)
            if self.literal_int_consts.contains(&id.name) && self.constants.contains_key(&id.name))
    }

    /// The last type other than Unit that `name` held, innermost scope first.
    pub fn last_real_type(&self, name: &str) -> Option<&ZymbolType> {
        self.real_types.iter().rev().find_map(|scope| scope.get(name))
    }

    /// Record `ty` as what `name` really holds, unless it is Unit.
    pub fn note_real_type(&mut self, name: &str, ty: &ZymbolType) {
        if *ty == ZymbolType::Unit {
            return;
        }
        if let Some(scope) = self.real_types.last_mut() {
            scope.insert(name.to_string(), ty.clone());
        }
    }

    /// Give `name` the type `ty` in the scope at `depth` — where the name was
    /// born — or define it in the current scope when `depth` is `None`.
    pub fn assign_var_at(&mut self, depth: Option<usize>, name: &str, ty: ZymbolType) {
        match depth.and_then(|d| self.scopes.get_mut(d)) {
            Some(scope) => { scope.insert(name.to_string(), ty); }
            None => self.define_var(name, ty),
        }
    }

    /// `note_real_type` for the scope at `depth`, as `assign_var_at` places it.
    pub fn note_real_type_at(&mut self, depth: Option<usize>, name: &str, ty: &ZymbolType) {
        if *ty == ZymbolType::Unit {
            return;
        }
        match depth.and_then(|d| self.real_types.get_mut(d)) {
            Some(scope) => { scope.insert(name.to_string(), ty.clone()); }
            None => self.note_real_type(name, ty),
        }
    }

    /// Define a variable in the current scope
    pub fn define_var(&mut self, name: &str, ty: ZymbolType) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_string(), ty);
        }
    }

    /// Define a constant
    pub fn define_const(&mut self, name: &str, ty: ZymbolType) {
        self.constants.insert(name.to_string(), ty);
    }

    /// Define a function
    pub fn define_function(&mut self, name: &str, params: Vec<ZymbolType>, return_type: ZymbolType) {
        self.functions.insert(name.to_string(), (params, return_type));
    }

    /// Look up a variable's type
    pub fn lookup_var(&self, name: &str) -> Option<&ZymbolType> {
        // Check constants first
        if let Some(ty) = self.constants.get(name) {
            return Some(ty);
        }
        // Check scopes from innermost to outermost
        for scope in self.scopes.iter().rev() {
            if let Some(ty) = scope.get(name) {
                return Some(ty);
            }
        }
        None
    }

    /// The INDEX of the innermost open scope, in the same numbering
    /// [`Self::var_depth`] answers in — the two are compared directly, so they
    /// have to count the same way. Returning the length instead put a
    /// function's own parameters one below its own boundary, which reported
    /// every parameter as reached out of scope.
    pub fn current_scope(&self) -> usize {
        self.scopes.len().saturating_sub(1)
    }

    /// Which scope a name resolves in, innermost first. `None` for a constant:
    /// a constant is global by MEM-1 and reaching one is never a crossing.
    pub fn var_depth(&self, name: &str) -> Option<usize> {
        if self.constants.contains_key(name) {
            return None;
        }
        self.scopes.iter().rposition(|scope| scope.contains_key(name))
    }

    /// Look up a function's signature
    pub fn lookup_function(&self, name: &str) -> Option<&(Vec<ZymbolType>, ZymbolType)> {
        self.functions.get(name)
    }

    /// Check if a name is a constant
    pub fn is_constant(&self, name: &str) -> bool {
        self.constants.contains_key(name)
    }
}

impl Default for TypeEnv {
    fn default() -> Self {
        Self::new()
    }
}

/// Type checker for Zymbol programs
#[derive(Debug)]
pub struct TypeChecker {
    /// Type environment
    env: TypeEnv,
    /// Collected errors (fatal)
    errors: Vec<Diagnostic>,
    /// Collected warnings (non-fatal)
    warnings: Vec<Diagnostic>,
    /// Import aliases registered in the current program (e.g. `u` from `<# ./utils <= u`)
    /// These are valid identifiers that resolve to modules, not regular variables.
    module_aliases: HashSet<String>,
    /// Parameter counts of the functions each alias can reach, so that
    /// `m::f(a, b)` is checked the same way `f(a, b)` already was. Empty
    /// unless a caller supplies it with [`Self::set_module_arities`] — a
    /// qualified call is left unchecked rather than guessed at.
    module_arities: crate::call_arity::AliasArities,
    /// MEM-2. One entry per strong environment currently open — a named
    /// function or a lambda — holding the scope depth at which it began. A name
    /// that resolves BELOW the innermost of these was reached out of the
    /// environment that is reading it, which is the crossing the premise
    /// forbids. Empty at file level, where there is nothing to cross.
    strong_boundary: Vec<usize>,
    /// The scope each enclosing lambda opened, innermost last. A lambda reads
    /// what is around it but its writes stay inside it (MEM-6), so an
    /// assignment never gives a type to a name born below this floor (GLB-092).
    lambda_floor: Vec<usize>,
    /// What the `<~` of each open block-bodied lambda give, innermost last.
    lambda_returns: Vec<Vec<ZymbolType>>,
    /// The line of the import that bound each module alias, for MEM-7's
    /// refusal of a file variable that takes an alias's name (GLB-070).
    alias_lines: HashMap<String, usize>,
    /// The names already refused: once per name, at its first binding, as zyjs
    /// does — every later assignment is the same fault.
    alias_refused: HashSet<String>,
    /// Whether the file being checked is a module. In a module the top level is
    /// not "the file's variables" but the module's own STATE, which MEM-4 says
    /// its functions are the ones that read and write it. Without this the
    /// detector reported MEM-4 as a violation of MEM-2 — which is what the
    /// first measurement was: almost every hit in the applications was a module
    /// function reading its own module's state.
    is_module: bool,
    /// Which slots of each module function are `<~` outputs, so `m::f(x<~)` is
    /// checked like `f(x<~)`. Supplied beside the arities; empty means unchecked.
    module_out_slots: crate::call_arity::AliasOutSlots,
    /// What each user-module alias exports, so a member it does not have is
    /// refused before the program runs (ZYVM-008). Supplied beside the
    /// arities; an alias with no entry is left to run time.
    module_exports: crate::call_arity::AliasExports,
    /// Nesting depth of @ loop bodies currently being analyzed.
    /// Used to suppress "redundant °" warnings inside loops, where every iteration
    /// re-executes the same statement (°x is needed on every iteration, not just the first).
    loop_depth: u32,
    /// Where `°` can anchor: one entry per frame — the file, a function, a
    /// lambda — holding the depth of its own scope and then of each `@` open in it.
    hot_frames: Vec<Vec<usize>>,
    /// The hot names a loop announced and no statement has written yet.
    hot_unwritten: HashSet<String>,
    /// Range bounds an enclosing `?` has already compared against something, so
    /// the "direction decided at runtime" warning stays quiet on the loops that
    /// are guarded correctly. Keys come from [`Self::expr_key`].
    guarded_bounds: Vec<String>,
    /// During parameter-constraint collection only: names in the function body
    /// that are bound to a collection literal, and which of the two things the
    /// bracket then means on them.
    ///
    /// The bracket addresses a POSITION in an array, a string or a positional
    /// tuple, and a KEY in a dictionary, so `f(k) { <~ d[k] }` says nothing
    /// about `k` until the receiver is known. Reading it out of the type
    /// environment is not possible here: locals are all `Any` at this point.
    /// Populated per function and cleared with the constraints.
    index_receiver_kinds: HashMap<String, IndexKind>,
    /// Which parameter slots of each function are `<~` outputs. A `<~` slot
    /// promises the change travels back to the caller, so the argument has to be
    /// something that can be written to (REFERENCE.md L34).
    output_slots: HashMap<String, Vec<usize>>,
    /// Each function's parameters as its CALLER writes them — `a, b, c<~` — for
    /// the `expected signature:` help of an arity error (GLB-040). `<~` is
    /// there because the call has to spell it; `~` is not, because a working
    /// copy never reaches the caller.
    param_lists: HashMap<String, String>,
}

impl TypeChecker {
    /// Note which of `func`'s parameter slots are `<~` outputs, so that calls to
    /// it can be checked (REFERENCE.md L34). Functions with no output parameter
    /// — nearly all of them — record nothing.
    fn record_output_slots(&mut self, func: &zymbol_ast::FunctionDecl) {
        let slots: Vec<usize> = func.parameters.iter().enumerate()
            .filter(|(_, p)| matches!(p.kind, zymbol_ast::ParameterKind::Output))
            .map(|(i, _)| i)
            .collect();
        if !slots.is_empty() {
            self.output_slots.insert(func.name.clone(), slots);
        }
        let written: Vec<String> = func.parameters.iter()
            .map(|p| match p.kind {
                zymbol_ast::ParameterKind::Output => format!("{}<~", p.name),
                _ => p.name.clone(),
            })
            .collect();
        self.param_lists.insert(func.name.clone(), written.join(", "));
    }

    /// A `<~` parameter sends its change back to the caller's variable. When the
    /// argument is not a name there is nothing to send it back to, and the write
    /// is silently lost — so the call is rejected instead (REFERENCE.md L34).
    fn check_output_arguments(&mut self, name: &str, arguments: &[Expr]) {
        let Some(slots) = self.output_slots.get(name).cloned() else { return };
        for i in slots {
            let Some(arg) = arguments.get(i) else { continue };
            if matches!(arg.unwrap_group(), Expr::Identifier(_)) {
                continue;
            }
            self.errors.push(
                Diagnostic::error(format!(
                    "argument {} of '{}' is an output parameter '<~' and needs a variable, \
                     not an expression",
                    i + 1, name
                ))
                .with_span(arg.span())
                .with_help(
                    "'<~' writes the change back into the caller's variable; there is \
                     nowhere to write an expression back to — assign it to a variable first"
                )
            );
        }
    }

    /// The call site must spell `<~` on exactly the arguments the callee declares
    /// as outputs (REFERENCE.md L36). The mark is redundant with the signature on
    /// purpose: it states the same contract where the consequence lands, so a
    /// reader can see which arguments come back changed without opening the
    /// function. Being required is what keeps it from drifting out of date.
    ///
    /// `slots` is `None` when the callee's signature is not known — a qualified
    /// call into a module that could not be resolved — and the call is then left
    /// unchecked rather than guessed at.
    fn check_out_marks(
        &mut self,
        name: &str,
        slots: Option<&[usize]>,
        call: &zymbol_ast::FunctionCallExpr,
    ) {
        let Some(slots) = slots else { return };
        for (i, arg) in call.arguments.iter().enumerate() {
            let declared = slots.contains(&i);
            let marked = call.out_args.contains(&i);
            if declared == marked {
                continue;
            }
            let d = if declared {
                Diagnostic::error(format!(
                    "argument {} of '{}' is an output parameter and must be marked '<~' \
                     at the call site",
                    i + 1, name
                ))
                .with_help(
                    "write the argument as 'name<~' — the mark says the value comes back \
                     changed, so a reader does not have to open the function to find out"
                )
            } else {
                Diagnostic::error(format!(
                    "argument {} of '{}' is marked '<~' but the function does not declare \
                     it as an output parameter",
                    i + 1, name
                ))
                .with_help("drop the '<~', or declare the parameter as an output in the signature")
            };
            self.errors.push(d.with_span(arg.span()));
        }
        // The same variable as two output arguments (GLB-117, S2). An output
        // parameter IS the caller's variable for as long as the call lasts, and
        // one variable cannot be two parameters at once. It used to be copied
        // into both, and the second write-back discarded the first in silence:
        // `h(e<~, e<~)` kept only what the second parameter wrote.
        let mut seen: Vec<&str> = Vec::new();
        for &i in &call.out_args {
            let Some(Expr::Identifier(id)) = call.arguments.get(i).map(|a| a.unwrap_group()) else {
                continue;
            };
            if seen.contains(&id.name.as_str()) {
                self.errors.push(
                    Diagnostic::error(format!(
                        "'{}' is given to '{}' as an output argument twice",
                        id.name, name
                    ))
                    .with_span(call.arguments[i].span())
                    .with_help(
                        "an output parameter is the caller's own variable while the call lasts, \
                         so one variable cannot be two of them — what one wrote would be lost to \
                         the other; give each '<~' a variable of its own"
                    )
                );
            } else {
                seen.push(&id.name);
            }
        }
    }

    /// Create a new type checker
    pub fn new() -> Self {
        Self {
            env: TypeEnv::new(),
            errors: Vec::new(),
            warnings: Vec::new(),
            module_aliases: HashSet::new(),
            module_arities: crate::call_arity::AliasArities::new(),
            strong_boundary: Vec::new(),
            lambda_floor: Vec::new(),
            lambda_returns: Vec::new(),
            alias_lines: HashMap::new(),
            alias_refused: HashSet::new(),
            is_module: false,
            module_out_slots: crate::call_arity::AliasOutSlots::new(),
            module_exports: crate::call_arity::AliasExports::new(),
            loop_depth: 0,
            hot_frames: vec![vec![0]],
            hot_unwritten: HashSet::new(),
            guarded_bounds: Vec::new(),
            index_receiver_kinds: HashMap::new(),
            output_slots: HashMap::new(),
            param_lists: HashMap::new(),
        }
    }

    /// A stable key for the expressions that show up as range bounds, so a
    /// guard can be matched against the bound it protects. `None` for anything
    /// more complex than a name, a field, an index or a `$#` over one of those
    /// — an unrecognized shape simply is not treated as guarded.
    fn expr_key(expr: &Expr) -> Option<String> {
        match expr.unwrap_group() {
            Expr::Identifier(id) => Some(id.name.clone()),
            Expr::CollectionLength(op) => {
                Some(format!("{}$#", Self::expr_key(&op.collection)?))
            }
            Expr::MemberAccess(m) => {
                Some(format!("{}.{}", Self::expr_key(&m.object)?, m.field))
            }
            Expr::Index(ix) => Some(format!(
                "{}[{}]",
                Self::expr_key(&ix.array)?,
                Self::expr_key(&ix.index)
                    .or_else(|| match ix.index.unwrap_group() {
                        Expr::Literal(lit) => Some(format!("{:?}", lit.value)),
                        _ => None,
                    })?
            )),
            _ => None,
        }
    }

    /// The range bounds a condition vouches for: both sides of any comparison
    /// it contains, including the operands of `&&`/`||` chains.
    fn guarded_bounds(cond: &Expr) -> Vec<String> {
        let mut out = Vec::new();
        fn walk(e: &Expr, out: &mut Vec<String>) {
            if let Expr::Binary(b) = e.unwrap_group() {
                match b.op {
                    BinaryOp::Lt | BinaryOp::Gt | BinaryOp::Le
                    | BinaryOp::Ge | BinaryOp::Eq | BinaryOp::Neq => {
                        out.extend(TypeChecker::expr_key(&b.left));
                        out.extend(TypeChecker::expr_key(&b.right));
                    }
                    BinaryOp::And | BinaryOp::Or => {
                        walk(&b.left, out);
                        walk(&b.right, out);
                    }
                    _ => {}
                }
            }
        }
        walk(cond, &mut out);
        out
    }

    /// Supply the parameter counts behind each import alias, enabling the arity
    /// check on `alias::func(...)` calls.
    ///
    /// Build the table with [`module_arities`](crate::module_arities) to read
    /// modules from disk, or assemble it from editor buffers — the LSP checks
    /// what is on screen, which may not be what is saved.
    /// Supply the output-parameter slots behind each import alias, enabling the
    /// call-site mark check on `m::f(x<~)` (REFERENCE.md L36).
    pub fn set_module_out_slots(&mut self, slots: crate::call_arity::AliasOutSlots) {
        self.module_out_slots = slots;
    }

    pub fn set_module_arities(&mut self, arities: crate::call_arity::AliasArities) {
        self.module_arities = arities;
    }

    /// Supply what each user-module alias exports, enabling the refusal of
    /// `m.nada` and `m::nada()` before the program runs (ZYVM-008).
    pub fn set_module_exports(&mut self, exports: crate::call_arity::AliasExports) {
        self.module_exports = exports;
    }

    /// The exports behind `alias`, when it names a module and not a variable
    /// that happens to share its name.
    fn exports_of_alias(&self, alias: &str, scoped: bool) -> Option<&crate::call_arity::ModuleExports> {
        // Only behind a `.`: `m::f` names the module whatever the scope holds
        // (GLB-070).
        if !scoped && self.env.lookup_var(alias).is_some() {
            return None;
        }
        self.module_exports.get(alias)
    }

    /// Check a program and return all diagnostics (errors + warnings)
    pub fn check(&mut self, program: &Program) -> Vec<Diagnostic> {
        self.errors.clear();
        self.warnings.clear();

        // Register import aliases so they are not flagged as undefined variables
        self.module_aliases.clear();
        self.alias_lines.clear();
        self.alias_refused.clear();
        for import in &program.imports {
            self.module_aliases.insert(import.alias.clone());
            self.alias_lines.insert(import.alias.clone(), import.span.start.line as usize);
        }

        self.is_module = program.module_decl.is_some();
        self.check_name_collisions(program);
        self.check_exported_variables(program);

        // First pass: collect function declarations with placeholder types
        for stmt in &program.statements {
            if let Statement::FunctionDecl(func) = stmt {
                let param_types: Vec<ZymbolType> = func.parameters.iter()
                    .map(|_| ZymbolType::Any)
                    .collect();
                self.record_output_slots(func);
                self.env.define_function(&func.name, param_types, ZymbolType::Any);
            }
        }

        // Second pass: infer function parameter and return types
        for stmt in &program.statements {
            if let Statement::FunctionDecl(func) = stmt {
                let (param_types, return_type) = self.infer_function_signature(func);
                self.env.define_function(&func.name, param_types, return_type);
            }
        }

        // Third pass: check statements with inferred types
        for stmt in &program.statements {
            self.check_statement(stmt);
        }

        // Return all diagnostics combined
        let mut all = std::mem::take(&mut self.errors);
        all.extend(std::mem::take(&mut self.warnings));
        all
    }

    /// The `<~` of a file ends the program (GAP-ZYB-006), so its value is the
    /// exit status the operating system receives: a whole number.
    fn check_exit_status(&mut self, t: &ZymbolType, span: Span) {
        if matches!(t, ZymbolType::Int | ZymbolType::Number | ZymbolType::Any | ZymbolType::Unknown) {
            return;
        }
        self.errors.push(
            Diagnostic::error(format!(
                "a top-level `<~` ends the program, so its value is the exit status and must be a whole number — this one is {}",
                t.name()
            ))
            .with_span(span)
            .with_help(
                "`<~ 0` for success and `<~ 1` (or another number) for failure; \
                 to print something before leaving, use `>>` on the line above",
            ),
        );
    }

    /// Does this value fit as an element of this collection? (L46)
    ///
    /// One place for the whole edit family, because it had been one place for
    /// one member of it: decision 15 says `[…]` is homogeneous **and gets
    /// checked**, and until v0.0.9 the check ran on the literal and on `$+`
    /// only. `$++`, `$+[i]` and `[i]$~` each turned a `[…]` heterogeneous with
    /// nobody declaring it, in all three engines, and `#?` then answered `##[`
    /// — a list nobody wrote.
    ///
    /// Says nothing where it knows nothing: a collection that is not a
    /// statically known array, or an element whose type could not be inferred,
    /// passes. `#[…]` declares its mix and is `Array(Any)`, which every type is
    /// compatible with, so the escape hatch keeps working.
    fn check_element_fits(
        &mut self,
        verb: &str,
        collection_type: &ZymbolType,
        element_type: &ZymbolType,
        span: zymbol_span::Span,
    ) {
        let ZymbolType::Array(elem_type) = collection_type else { return };
        if self.types_compatible(element_type, elem_type) {
            return;
        }
        self.errors.push(
            Diagnostic::error(format!(
                "cannot {verb} {} to {}: type mismatch",
                element_type.name(),
                collection_type.name()
            ))
            .with_span(span)
            .with_help(format!("expected element of type {}", elem_type.name())),
        );
    }

    /// Check a program and return only errors (fatal type errors)
    pub fn check_errors(&mut self, program: &Program) -> Vec<Diagnostic> {
        self.errors.clear();
        self.warnings.clear();

        // Register import aliases so they are not flagged as undefined variables
        self.module_aliases.clear();
        self.alias_lines.clear();
        self.alias_refused.clear();
        for import in &program.imports {
            self.module_aliases.insert(import.alias.clone());
            self.alias_lines.insert(import.alias.clone(), import.span.start.line as usize);
        }

        self.is_module = program.module_decl.is_some();
        self.check_name_collisions(program);
        self.check_exported_variables(program);

        // First pass: collect function declarations with placeholder types
        for stmt in &program.statements {
            if let Statement::FunctionDecl(func) = stmt {
                let param_types: Vec<ZymbolType> = func.parameters.iter()
                    .map(|_| ZymbolType::Any)
                    .collect();
                self.record_output_slots(func);
                self.env.define_function(&func.name, param_types, ZymbolType::Any);
            }
        }

        // Second pass: infer function parameter and return types
        for stmt in &program.statements {
            if let Statement::FunctionDecl(func) = stmt {
                let (param_types, return_type) = self.infer_function_signature(func);
                self.env.define_function(&func.name, param_types, return_type);
            }
        }

        // Third pass: check statements with inferred types
        for stmt in &program.statements {
            self.check_statement(stmt);
        }

        std::mem::take(&mut self.errors)
    }

    /// Get only warnings (non-fatal type issues)
    pub fn get_warnings(&self) -> &[Diagnostic] {
        &self.warnings
    }

    /// Get only errors (fatal type issues)
    pub fn get_errors(&self) -> &[Diagnostic] {
        &self.errors
    }

    /// Check if there are any type errors
    pub fn has_errors(&self) -> bool {
        !self.errors.is_empty()
    }

    /// The scope a mark anchors to, in the frame being read (GUIDE § 4): the
    /// nearest loop's, or the one above it; the frame's own outside any loop.
    fn hot_depth(&self, anchor: HotAnchor) -> usize {
        let frame = self.hot_frames.last().expect("the file is a frame");
        let from_top = match anchor {
            HotAnchor::Loop => 1,
            HotAnchor::Above => 2,
        };
        frame[frame.len().saturating_sub(from_top)]
    }

    /// Whether a mark on `name` finds the variable already there. One of the
    /// file is not there for a function: `°x += 1` in it makes the function's
    /// own `x` (MEM-2).
    fn hot_exists(&self, name: &str) -> bool {
        self.env.lookup_var(name).is_some() && !self.crosses_strong_boundary(name)
    }

    /// A hot name nobody has written yet, in the scope at `depth`.
    fn predeclare_hot(&mut self, depth: usize, name: &str) {
        if !self.hot_exists(name) {
            self.env.assign_var_at(Some(depth), name, ZymbolType::Any);
            self.hot_unwritten.insert(name.to_string());
        }
    }

    /// Check a statement

    /// MEM-7 — one name, one thing, inside one strong environment.
    ///
    /// `zymbol-design/PREMISES.md` § 2. A strong environment is a module, a
    /// named function or a lambda; a light one is any block. Within one strong
    /// environment a name designates one thing. BETWEEN strong environments the
    /// same name is free — two modules may each hold an `x`, and a parameter may
    /// carry a file-level name — and that half is what makes the rule
    /// sustainable: four imported modules that could not reuse a name would not
    /// be.
    ///
    /// Four forms, all of which parsed and ran in silence before v0.0.10. The
    /// first is why this is an error and not a warning: `f(a, a)` called as
    /// `f(1, 2)` answered **2** in the tree-walker, **1** in the VM and 2 in the
    /// browser engine — a program whose value was decided by the engine that ran
    /// it. No corpus file wrote it, so nothing ever asked.
    fn check_name_collisions(&mut self, program: &Program) {

        let mut functions: HashMap<&str, Span> = HashMap::new();
        let mut file_vars: HashMap<&str, Span> = HashMap::new();

        for stmt in &program.statements {
            match stmt {
                Statement::FunctionDecl(func) => {
                    // One function, defined twice. The last one used to win, in
                    // silence: a redefinition is indistinguishable from an edit
                    // that forgot to delete what it replaced.
                    self.check_alias_name(&func.name, func.span, "function");
                    if let Some(first) = functions.get(func.name.as_str()) {
                        self.errors.push(
                            Diagnostic::error(format!(
                                "'{}' is defined twice in this file", func.name))
                                .with_span(func.span)
                                .with_help(format!(
                                    "inside one strong environment a name designates one thing \
                                     (first defined at line {}) — rename one, or delete the \
                                     definition this one replaces", first.start.line)));
                    } else {
                        functions.insert(func.name.as_str(), func.span);
                    }

                    let mut seen: HashMap<&str, Span> = HashMap::new();
                    for param in &func.parameters {
                        // A parameter carrying its own function's name shadows the
                        // function inside its own body: the body cannot call
                        // itself, and nothing says why.
                        if param.name == func.name {
                            self.errors.push(
                                Diagnostic::error(format!(
                                    "parameter '{}' has the same name as the function it \
                                     belongs to", param.name))
                                    .with_span(param.span)
                                    .with_help(
                                        "a function and its parameters share one strong \
                                         environment, so inside the body the name would \
                                         designate two things"));
                        }
                        if let Some(first) = seen.get(param.name.as_str()) {
                            self.errors.push(
                                Diagnostic::error(format!(
                                    "'{}' is declared twice in the parameters of '{}'",
                                    param.name, func.name))
                                    .with_span(param.span)
                                    .with_help(format!(
                                        "which argument the name refers to is undefined \
                                         (first declared at line {}) — the three engines \
                                         answered differently, so the program's value \
                                         depended on which one ran it", first.start.line)));
                        } else {
                            seen.insert(param.name.as_str(), param.span);
                        }
                    }
                }
                Statement::Assignment(a) => {
                    file_vars.entry(a.name.as_str()).or_insert(a.span);
                }
                _ => {}
            }
        }

        // A variable and a function under one name, in one file. They lived in
        // separate tables and never met, so `dato` and `dato()` both worked —
        // and a reader cannot tell which one a bare `dato` was meant to be.
        let mut both: Vec<(&str, Span, Span)> = functions.iter()
            .filter_map(|(n, fs)| file_vars.get(n).map(|vs| (*n, *fs, *vs)))
            .collect();
        both.sort_by_key(|(_, fs, _)| fs.start.line);
        for (name, fn_span, var_span) in both {
            let (first, second) = if var_span.start.line <= fn_span.start.line {
                (var_span, fn_span)
            } else {
                (fn_span, var_span)
            };
            self.errors.push(
                Diagnostic::error(format!(
                    "'{}' is both a variable and a function in this file", name))
                    .with_span(second)
                    .with_help(format!(
                        "a file is one strong environment and a name designates one thing \
                         in it (the other is at line {}) — they do not collide today only \
                         because they are looked up in different tables", first.start.line)));
        }
    }


    /// MEM-2 — a variable is visible only inside its own scope.
    ///
    /// `zymbol-design/PREMISES.md` § 2: a variable of the main scope is visible
    /// only in the main scope, and a function body is a different scope. Values
    /// cross that boundary as parameters (MEM-5), never by being in view.
    ///
    /// The rule held until 2026-08-24, when `5f74974` retired it to resolve
    /// ZyBank's `ERROR-ZYB-002` — the same body behaved differently depending on
    /// how it was reached, and of the two ways to make that coherent (isolate
    /// both paths, or capture in both) the second was taken. `GUIDE.md` § 10b,
    /// which documented the isolation as deliberate, was retired with it.
    ///
    /// **An error for a named function, a warning for a lambda**, decided
    /// 2026-09-13 with the measurement in hand. Across 1251 files the named
    /// function accounted for FOUR hits, all four in corpus files that test this
    /// very rule and none in the nine applications — so the isolation MEM-2 asks
    /// for costs nothing to restore. The lambda accounted for 68, including an
    /// example named `closure.zy` and two lessons of the course: capture there
    /// is idiomatic and taught, and taking it away is a separate decision.
    ///
    /// The asymmetry has a reason, and it is not the count. A lambda is written
    /// AT the point where it is created, so a reader sees it beside what it
    /// captures; a named function is defined far from where it is called.
    /// `ERROR-ZYB-002`'s incoherence was between one named function reached two
    /// ways — directly and as a value — which is a different question from
    /// whether a lambda may capture.
    /// `u` in `u.CONST` / `u::f()`: an alias no variable or function hides.
    /// The one place a module alias may stand without being a value.
    fn is_bare_module_alias(&self, expr: &Expr) -> bool {
        match expr.unwrap_group() {
            Expr::Identifier(id) => {
                self.module_aliases.contains(&id.name)
                    && self.env.lookup_var(&id.name).is_none()
                    && self.env.lookup_function(&id.name).is_none()
            }
            _ => false,
        }
    }

    fn check_reach_out_of_scope(&mut self, name: &str, span: zymbol_span::Span) {
        // Of a `_name` the variable analysis has said it already: one mistake,
        // one error.
        if name.starts_with('_') || !self.crosses_strong_boundary(name) {
            return;
        }
        self.errors.push(
            Diagnostic::error(format!(
                "'{}' is read from outside this function", name))
                .with_span(span)
                .with_help(format!(
                    "a function is a self-contained space: a value crosses into it \
                     as a parameter, never by being in view — pass '{}' as one", name)));
    }

    /// Check for type consistency on reassignment - this is a WARNING
    ///
    /// Unit on either side is not a change of type (GLB-043, decided
    /// 2026-09-25): emptying a variable with `##_`, or filling one that
    /// started empty, is the ordinary use of an absent value. What the
    /// new value is compared with is the last type that was not Unit.
    ///
    /// A name that lives on the other side of a function's boundary
    /// is not this assignment's: writing it inside a function makes a
    /// local (MEM-2), so there is no earlier type to compare with.
    /// It compared the function's `x` with the file's (GLB-058).
    ///
    /// `m = …` asks it, and so does `@ m:…` over a visible `m`, which writes
    /// the same variable (MEM-7, ERROR-GOL-017).
    /// `name` now holds a value of type `ty`, whatever wrote it: `=`, a loop's
    /// iterator, a pattern, `<<`, `<<|`, `><`.
    ///
    /// An assignment writes the name it reaches (MEM-7, one name, one thing): a
    /// name visible here, on this side of the strong boundary and not below the
    /// innermost lambda (whose writes stay in it, MEM-6), keeps living where it
    /// was born and its type changes THERE. It used to be defined again in the
    /// current scope, so after `? c { x = 3 }` the analyser had forgotten the 3
    /// and still warned that `x` was Unit (GLB-092, decided 2026-10-05) — and,
    /// for everything but `=`, `x = 1  @ x:["a"] { }  >> ["s", x]` was refused
    /// over an Int the loop had overwritten (GLB-190). A name not visible here
    /// is born here.
    fn bind(&mut self, name: &str, ty: ZymbolType) {
        let home = if self.crosses_strong_boundary(name) {
            None
        } else {
            self.env.var_depth(name)
                .filter(|&d| self.lambda_floor.last().is_none_or(|&floor| d >= floor))
        };
        self.env.note_real_type_at(home, name, &ty);
        self.env.assign_var_at(home, name, ty);
    }

    fn warn_type_change(&mut self, name: &str, value_type: &ZymbolType, span: Span) {
        let existing = if self.crosses_strong_boundary(name) {
            None
        } else {
            self.env.lookup_var(name).cloned()
        };
        if let Some(existing_type) = existing {
            let was = if existing_type == ZymbolType::Unit {
                self.env.last_real_type(name).cloned()
            } else {
                Some(existing_type)
            };
            if let Some(was) = was {
                if *value_type != ZymbolType::Unit && !was.is_compatible_with(value_type) {
                    self.warnings.push(
                        Diagnostic::warning(format!(
                            "type mismatch: '{}' was {} but assigned {}",
                            name, was.name(), value_type.name()
                        ))
                        .with_span(span)
                    );
                }
            }
        }
    }

    /// Whether `name`, visible here, belongs to a scope outside the innermost
    /// strong environment — the crossing MEM-2 forbids, for a read and for `\`.
    fn crosses_strong_boundary(&self, name: &str) -> bool {
        let Some(&boundary) = self.strong_boundary.last() else {
            return false;               // file level: nothing to cross
        };
        // `None` is a constant, which MEM-1 makes global on purpose.
        let Some(depth) = self.env.var_depth(name) else {
            return false;
        };
        if depth >= boundary {
            return false;               // its own parameter, or its own local
        }
        if self.is_module && depth == 0 {
            // MEM-4, not a crossing: a module's functions are exactly who may
            // read and write its state, and a module body has no other top
            // level for MEM-2 to be about.
            return false;
        }
        true
    }

    /// `\ name` — MEM-8, decided 2026-09-25 (GLB-055).
    ///
    /// `\` is a statement about a lifetime, and one that names nothing alive is
    /// a wrong statement. Whether a `\` RAN is only known at run time — that is
    /// why a second `\ x` is a run-time error — but whether a name is visible
    /// here is decided the way a read decides it: `? #0 { >> nada ¶ }` was
    /// already refused before anything runs. Before this, both Rust engines
    /// accepted `\ nada` in silence, and `\ f`, `\ m` and a `\ K` inside a
    /// function were statements that did nothing at all.
    ///
    /// Only a variable can be destroyed: a constant (MEM-1), a function and a
    /// module alias live as long as the program.
    fn check_lifetime_end(&mut self, name: &str, span: Span) {
        if self.env.is_constant(name) {
            self.errors.push(
                Diagnostic::error(format!("cannot destroy constant '{}'", name))
                    .with_span(span)
                    .with_help("a constant lives as long as the program; only a variable can be destroyed"));
        } else if self.env.lookup_var(name).is_some() {
            if !name.starts_with('_') && self.crosses_strong_boundary(name) {
                self.errors.push(
                    Diagnostic::error(format!(
                        "'{}' is destroyed from outside this function", name))
                        .with_span(span)
                        .with_help("a function is a self-contained space: it can end the life of its own names, never of one it cannot see"));
            }
        } else if self.env.lookup_function(name).is_some() {
            self.errors.push(
                Diagnostic::error(format!("cannot destroy function '{}'", name))
                    .with_span(span)
                    .with_help("a function lives as long as the program; only a variable can be destroyed"));
        } else if self.module_aliases.contains(name) {
            self.errors.push(
                Diagnostic::error(format!("cannot destroy module alias '{}'", name))
                    .with_span(span)
                    .with_help("a module alias lives as long as the program; only a variable can be destroyed"));
        } else {
            self.errors.push(
                Diagnostic::error(format!("undefined variable '{}'", name))
                    .with_span(span)
                    .with_help("variables must be defined before use"));
        }
    }

    /// A module's `#>` block names constants and functions; a variable is the
    /// module's own state and cannot leave it (P4-3 E6, decided 2026-09-26).
    /// Refused here, on the export block and before anything runs, because
    /// this analysis is what every engine runs on a module it loads. It was
    /// refused only where the name was READ — at run time in two engines, at
    /// compile time in the VM — and `zymbol check` said `E005: Item 'n' not
    /// found in module`, which is false: `n` is there.
    fn check_exported_variables(&mut self, program: &Program) {
        let Some(export_block) = program.module_decl.as_ref()
            .and_then(|m| m.export_block.as_ref()) else { return };
        let variables: HashSet<&str> = program.statements.iter()
            .filter_map(|s| match s {
                Statement::Assignment(a) => Some(a.name.as_str()),
                _ => None,
            })
            .collect();
        for item in &export_block.items {
            if let zymbol_ast::ExportItem::Own { name, span, .. } = item {
                if variables.contains(name.as_str()) {
                    self.errors.push(
                        Diagnostic::error(format!(
                            "'{}' is a variable: a module exports constants and functions", name))
                            .with_span(*span)
                            .with_help("declare it with ':=' if it never changes, or export a function that returns it"));
                }
            }
        }
    }

    /// MEM-7 reaches the import alias (GLB-070, decided 2026-09-26): within a
    /// strong environment a name designates one thing, and the file — or the
    /// module — is one. A variable, a constant or a function of the file that
    /// takes an alias's name made `m.K` mean the variable in one place and the
    /// module in another. Inside a function the name is free, and there the
    /// variable hides the alias behind a `.`.
    fn check_alias_name(&mut self, name: &str, span: Span, kind: &str) {
        if !self.strong_boundary.is_empty() {
            return;
        }
        let Some(&import_line) = self.alias_lines.get(name) else { return };
        if !self.alias_refused.insert(name.to_string()) {
            return;
        }
        self.errors.push(
            Diagnostic::error(format!(
                "'{}' is both a module alias and a {} in this file", name, kind))
                .with_span(span)
                .with_help(format!(
                    "a file is one strong environment and a name designates one thing in it \
                     (the import is at line {}) — rename the {}; inside a function the name is free",
                    import_line, kind)));
    }

    fn check_statement(&mut self, stmt: &Statement) {
        match stmt {
            Statement::Assignment(assign) => {
                self.check_alias_name(&assign.name, assign.span, "variable");
                // A marked assignment brings its name into being, before its
                // value is read: `total = °total + n` reads it there.
                if let Some(anchor) = assign.anchor {
                    if self.hot_exists(&assign.name)
                        && !self.hot_unwritten.contains(&assign.name)
                        && self.loop_depth == 0
                    {
                        // Variable already defined outside any loop — hot-def marker is redundant.
                        // Inside loops we suppress this: the loop body executes N times and
                        // `°` is the accumulation marker for every iteration, not just the first.
                        let marker = match anchor {
                            HotAnchor::Above => format!("°{}", assign.name),
                            HotAnchor::Loop => format!("{}°", assign.name),
                        };
                        self.warnings.push(
                            Diagnostic::warning(format!(
                                "'{}' is already defined — `°` initializer is redundant; remove it",
                                marker
                            ))
                            .with_span(assign.span)
                            .with_help("use `°` only on the first assignment to auto-initialize")
                        );
                    }
                    self.predeclare_hot(self.hot_depth(anchor), &assign.name);
                    // `^` stays at its neutral, whatever is on its right.
                    if self.hot_unwritten.remove(&assign.name) {
                        if let Expr::Binary(bin) = assign.value.unwrap_group() {
                            if bin.op == BinaryOp::Pow
                                && matches!(bin.left.unwrap_group(), Expr::Identifier(lhs) if lhs.name == assign.name)
                            {
                                self.warnings.push(
                                    Diagnostic::warning(format!(
                                        "'{}°' hot-initialized to 0 — '^' will always produce 0",
                                        assign.name
                                    ))
                                    .with_span(assign.span)
                                );
                            }
                        }
                    }
                }

                let value_type = self.infer_expr(&assign.value);

                // Check if reassigning a constant - this is an ERROR
                if self.env.is_constant(&assign.name) {
                    self.errors.push(
                        Diagnostic::error(format!("cannot reassign constant '{}'", assign.name))
                            .with_span(assign.span)
                            .with_help("constants declared with ':=' cannot be modified")
                    );
                    return;
                }

                self.warn_type_change(&assign.name, &value_type, assign.span);

                self.bind(&assign.name, value_type);
            }

            Statement::ConstDecl(const_decl) => {
                // A constant is declared once. The tree-walker refused a second
                // `C := …` at RUN time and the other two printed the new value;
                // the rule belongs here, where `check` sees it and all three
                // inherit it — the same place `C = 2` is refused (D5,
                // GLB-019 C).
                if self.env.is_constant(&const_decl.name) {
                    self.errors.push(
                        Diagnostic::error(format!(
                            "constant '{}' already declared", const_decl.name))
                            .with_span(const_decl.span)
                            .with_help("a constant is declared once; use a different name")
                    );
                    return;
                }
                self.check_alias_name(&const_decl.name, const_decl.span, "constant");
                let value_type = self.infer_expr(&const_decl.value);
                if TypeEnv::is_int_literal(&const_decl.value) {
                    self.env.note_literal_int_const(&const_decl.name);
                }
                self.env.define_const(&const_decl.name, value_type);
            }

            Statement::Output(output) => {
                // An edit that starts a line inside a `>>` is printed, not made
                // (GLB-137, decided by the author 2026-10-16). A line break
                // does not end an output — 181 programs of the workspace spread
                // one over several lines — so `>> "a"⏎d["z"]$~ 2` prints the
                // dictionary the edit would build and leaves `d` as it was,
                // where a reader sees a statement of its own.
                let mut prev_line = output.span.start.line;
                for expr in &output.exprs {
                    let span = expr.span();
                    let is_edit = matches!(
                        expr.unwrap_group(),
                        Expr::CollectionUpdate(_)
                            | Expr::CollectionAppend(_)
                            | Expr::CollectionInsert(_)
                            | Expr::CollectionRemoveValue(_)
                            | Expr::CollectionRemoveAll(_)
                            | Expr::CollectionRemoveAt(_)
                            | Expr::CollectionRemoveRange(_)
                            | Expr::CollectionSortAsc(_)
                            | Expr::CollectionSortDesc(_)
                            | Expr::CollectionSortCustom(_)
                            | Expr::ConcatBuild(_)
                    );
                    if is_edit && span.start.line > prev_line {
                        self.warnings.push(
                            Diagnostic::warning(
                                "this line continues the `>>` above: an edit here is printed, \
                                 not made — end the output with ¶ to make it a statement"
                                    .to_string(),
                            )
                            .with_span(span),
                        );
                    }
                    prev_line = span.end.line;
                }
                for expr in &output.exprs {
                    // Hot/pre_hot identifiers in output context are always wrong:
                    // `°` marks initialization, but >> is a read operation.
                    //
                    // The marker is on the NAME, so whatever is done to that name
                    // afterwards does not change the fact: `>> °acc[1] ¶` is the
                    // same mistake as `>> °acc ¶`. This used to look at the
                    // expression itself, so a subscript, a navigation or a slice
                    // in between hid it and the two Rust engines printed the
                    // value while zyjs refused it (GLB-035, decided 2026-09-23).
                    // Directly the name, or the name underneath a subscript.
                    // The two are not the same question: `x°[i]` is a legitimate
                    // EDIT target — `syntax-variables/hot-index-edit` declares
                    // it and all three engines run it — so only the PREFIX is
                    // wrong once something is done to the name. `°x` anchors
                    // above the loop and `x°` anchors at it; reading through the
                    // first asks for an anchoring that a read cannot give.
                    let direct = matches!(expr, Expr::Identifier(_));
                    if let Some(ident) = hot_base_ident(expr) {
                        if (direct && (ident.hot || ident.pre_hot)) || ident.pre_hot {
                            // The `°` marker must be dropped regardless of its
                            // position (prefix `pre_hot` or suffix `hot`): output
                            // just reads the bare name.
                            let corrected = format!(">> {} ¶", ident.name);
                            self.errors.push(
                                Diagnostic::error(format!(
                                    "`°` has no effect in output context — use `{}`",
                                    corrected
                                ))
                                .with_span(ident.span)
                                .with_help("the `°` marker is for initialization in assignments, not for reading")
                            );
                        }
                    }
                    self.infer_expr(expr);
                }
            }

            Statement::Input(input) => {
                // The prompt is printed before the line is read: its names must
                // already exist, the one being read included.
                if let Some(zymbol_ast::InputPrompt::Interpolated(parts)) = &input.prompt {
                    for part in parts {
                        if let zymbol_lexer::StringPart::Variable(name) = part {
                            self.check_interpolated_name(name, input.span);
                        }
                    }
                }
                // `<< C` writes what was read into the name, so a constant
                // refuses it exactly as `C = 2` does (D5). The tree-walker and
                // the VM used to overwrite it in silence.
                if self.env.is_constant(&input.variable) {
                    self.errors.push(
                        Diagnostic::error(format!(
                            "cannot reassign constant '{}'", input.variable))
                            .with_span(input.span)
                            .with_help("constants declared with ':=' cannot be modified")
                    );
                    return;
                }
                // The name holds what the marker reads — the table of GUIDE
                // § Input `<<`. It was a String in every case ("input always
                // produces a string"), so `<< ### n` then `n * 2` warned
                // `non-numeric type: String` on a program that prints 14
                // (GLB-098, decided 2026-10-06). `#|…|` reads a number when the
                // line is one and the text when it is not: the input decides,
                // and the analyser cannot tell.
                let read = match input.cast {
                    zymbol_ast::InputCast::String | zymbol_ast::InputCast::Text { .. } => ZymbolType::String,
                    zymbol_ast::InputCast::Int { .. } => ZymbolType::Int,
                    zymbol_ast::InputCast::Float | zymbol_ast::InputCast::Decimal { .. } => ZymbolType::Float,
                    zymbol_ast::InputCast::Char => ZymbolType::Char,
                    zymbol_ast::InputCast::Numeric => ZymbolType::Any,
                };
                self.check_alias_name(&input.variable, input.span, "variable");
                self.bind(&input.variable, read);
            }

            Statement::CliArgsCapture(capture) => {
                // >< identifier — declares identifier as Array in the current scope
                self.check_alias_name(&capture.variable_name, capture.span, "variable");
                self.bind(&capture.variable_name, ZymbolType::Array(Box::new(ZymbolType::String)));
            }

            Statement::If(if_stmt) => {
                let cond_type = self.infer_expr(&if_stmt.condition);
                // A condition is a Bool and nothing else (GLB-121). It was a
                // warning while the three engines each took their own branch
                // under it; where the type is known the program is refused,
                // and where it is not the engines raise a `##Type`.
                if !matches!(cond_type, ZymbolType::Bool | ZymbolType::Any | ZymbolType::Unknown) {
                    self.errors.push(
                        Diagnostic::error(format!(
                            "a condition must be a Bool, got {}",
                            cond_type.name()
                        ))
                        .with_span(if_stmt.condition.span())
                    );
                }

                // Check then block. A comparison in the condition guards the
                // range bounds it names for the whole block — `? n >= 2 { @ i:2..n … }`
                // is the correct way to write that loop and must not be warned about.
                let guarded = Self::guarded_bounds(&if_stmt.condition);
                let guard_depth = self.guarded_bounds.len();
                self.guarded_bounds.extend(guarded);
                self.env.enter_scope();
                for stmt in &if_stmt.then_block.statements {
                    self.check_statement(stmt);
                }
                self.env.exit_scope();
                self.guarded_bounds.truncate(guard_depth);

                // Check else-if branches
                for branch in &if_stmt.else_if_branches {
                    let branch_cond_type = self.infer_expr(&branch.condition);
                    if !matches!(branch_cond_type, ZymbolType::Bool | ZymbolType::Any | ZymbolType::Unknown) {
                        self.errors.push(
                            Diagnostic::error(format!(
                                "a condition must be a Bool, got {}",
                                branch_cond_type.name()
                            ))
                            .with_span(branch.condition.span())
                        );
                    }

                    self.env.enter_scope();
                    for stmt in &branch.block.statements {
                        self.check_statement(stmt);
                    }
                    self.env.exit_scope();
                }

                // Check else block
                if let Some(else_block) = &if_stmt.else_block {
                    self.env.enter_scope();
                    for stmt in &else_block.statements {
                        self.check_statement(stmt);
                    }
                    self.env.exit_scope();
                }
            }

            Statement::Loop(loop_stmt) => {
                // Check condition if present
                if let Some(condition) = &loop_stmt.condition {
                    let cond_type = self.infer_expr(condition);
                    let is_times_loop = matches!(cond_type, ZymbolType::Int | ZymbolType::Number)
                        || matches!(
                            condition.as_ref(),
                            Expr::Literal(lit) if matches!(lit.value, zymbol_common::Literal::Int(_))
                        );
                    // A specifier is a count (Int) or a condition (Bool); every
                    // engine refuses anything else at run time. Warned rather
                    // than errored because the inference behind `cond_type` is
                    // approximate, and a false positive here would reject code
                    // that runs correctly.
                    if !is_times_loop && !matches!(cond_type, ZymbolType::Bool | ZymbolType::Any | ZymbolType::Unknown) {
                        self.warnings.push(Self::int_division_help(&cond_type,
                            Diagnostic::warning(format!(
                                "loop expects a count or a condition, got {}",
                                cond_type.name()
                            ))
                            .with_span(condition.span())
                        ));
                    }
                }

                // A range infers its direction from its endpoints, so `i:2..n`
                // is not an empty range when n is 1 — it counts down, from 2 to
                // 1, which is how "walk the rest of the list" walks off the
                // front of a one-element list. Say so when the direction cannot
                // be read off the source.
                if let Some(iterable) = &loop_stmt.iterable {
                    if let Expr::Range(range) = iterable.unwrap_group() {
                        // Both bounds read off the source — an integer written
                        // there, `-1` included, or a constant declared with one
                        // — have a direction anyone can see (decided 2026-09-25,
                        // from `LIM_INI..LIM_FIN`; `-1..1` warned too, because
                        // `-1` is an expression).
                        let guarded = Self::expr_key(&range.end)
                            .is_some_and(|k| self.guarded_bounds.contains(&k));
                        if !guarded && !(self.env.is_known_int_bound(&range.start)
                                         && self.env.is_known_int_bound(&range.end)) {
                            self.warnings.push(
                                Diagnostic::warning(
                                    "range direction is decided at runtime: if the end \
                                     turns out to be lower than the start, this loop counts \
                                     down instead of not running. Guard the empty case."
                                        .to_string()
                                )
                                .with_span(range.span)
                            );
                        }
                    }
                }

                // The header is read before anything the body makes: a name
                // that only the body marks — `@ i:1..x { °x += i }` — is not
                // there when the loop starts.
                let iter_type = match &loop_stmt.iterable {
                    // A range is legal exactly here, so it is read without
                    // `infer_expr`, which refuses one anywhere else (D4).
                    Some(iterable) => if let Expr::Range(range) = iterable.unwrap_group() {
                        for bound in [Some(&range.start), Some(&range.end), range.step.as_ref()].into_iter().flatten() {
                            // Refused by every engine when the loop starts; said
                            // here because `1..n / 2` was an Int until v0.0.13.
                            if matches!(self.infer_expr(bound), ZymbolType::Float) {
                                self.warnings.push(Self::int_division_help(&ZymbolType::Float,
                                    Diagnostic::warning("a range counts in Int, got Float".to_string())
                                        .with_span(bound.span())
                                ));
                            }
                        }
                        ZymbolType::Int
                    } else {
                        match self.infer_expr(iterable) {
                            ZymbolType::Array(elem) => *elem,
                            ZymbolType::String => ZymbolType::Char,
                            _ => ZymbolType::Any,
                        }
                    },
                    None => ZymbolType::Int,
                };

                // What the body marks with `°` is there from its second pass
                // on, so it is declared before the body is read: `°x` above
                // the loop, `x°` in the loop's own scope.
                let hot = HotNames::of_loop(&loop_stmt.body);
                let above = self.hot_depth(HotAnchor::Loop);
                let mut turned = Vec::new();
                turned.extend(loop_stmt.iterator_var.clone());
                if let Some(pattern) = &loop_stmt.iterator_pattern {
                    turned.extend(pattern.bound_names());
                }
                for (name, _) in hot.above.iter().filter(|(n, _)| !turned.contains(n)) {
                    self.predeclare_hot(above, name);
                }

                self.env.enter_scope();

                // Define iterator variable
                if let Some(iter_var) = &loop_stmt.iterator_var {
                    // The iterator is written on every turn, so a constant
                    // refuses to be one (D5). The tree-walker and the VM left
                    // the loop's last value in it.
                    if self.env.is_constant(iter_var) {
                        self.errors.push(
                            Diagnostic::error(format!(
                                "cannot reassign constant '{}'", iter_var))
                                .with_span(loop_stmt.span)
                                .with_help("constants declared with ':=' cannot be modified")
                        );
                    } else {
                        self.check_alias_name(iter_var, loop_stmt.span, "variable");
                        // A visible `m` is the variable the loop writes, so a
                        // change of type is the same change `m = …` warns about
                        // (ERROR-GOL-017).
                        self.warn_type_change(iter_var, &iter_type, loop_stmt.span);
                        self.bind(iter_var, iter_type);
                    }
                }
                // `@ (k, v):pares` defines every name its pattern binds. The
                // element types are not known statically — the pattern may sit
                // over a tuple of mixed types, which is what a tuple is for — so
                // each name is `Any`, exactly as `(k, v) = par` leaves them.
                if let Some(pattern) = &loop_stmt.iterator_pattern {
                    if let Some(iterable) = &loop_stmt.iterable {
                        // D4: a pattern over a RANGE is refused here, not at the
                        // first element. A range yields Ints and no pattern
                        // destructures an Int, so the form can never come out
                        // right in any engine — which makes it syntactic, and a
                        // syntactic refusal does not depend on the flow and has
                        // none of GLB-008's false positives. The tree-walker
                        // failed on the first element, the VM said `range
                        // outside loop` about a range that is in one, and zyjs
                        // did not parse it at all.
                        if matches!(iterable.unwrap_group(), Expr::Range(_)) {
                            self.errors.push(
                                Diagnostic::error(
                                    "tuple pattern '( … )' requires a tuple, got Int",
                                )
                                .with_span(loop_stmt.span)
                                .with_help(
                                    "a range yields whole numbers; use '@ name:a..b' and no pattern",
                                ),
                            );
                        }
                    }
                    for name in pattern.bound_names() {
                        self.check_alias_name(&name, loop_stmt.span, "variable");
                        self.bind(&name, ZymbolType::Any);
                    }
                }

                let own = self.env.current_scope();
                self.hot_frames.last_mut().expect("the file is a frame").push(own);
                for (name, _) in &hot.here {
                    self.predeclare_hot(own, name);
                }

                self.loop_depth += 1;
                for stmt in &loop_stmt.body.statements {
                    self.check_statement(stmt);
                }
                self.loop_depth -= 1;
                self.hot_frames.last_mut().expect("the file is a frame").pop();
                self.env.exit_scope();
            }

            Statement::FunctionDecl(func) => {
                self.env.enter_scope();
                // MEM-2: a named function is a strong environment. Everything
                // the file holds is now outside it.
                self.strong_boundary.push(self.env.current_scope());
                self.hot_frames.push(vec![self.env.current_scope()]);
                let outer_returns = std::mem::take(&mut self.lambda_returns);

                // Get inferred parameter types from function signature
                let param_types = if let Some((params, _)) = self.env.lookup_function(&func.name).cloned() {
                    params
                } else {
                    vec![ZymbolType::Any; func.parameters.len()]
                };

                // Define parameters with their inferred types
                for (i, param) in func.parameters.iter().enumerate() {
                    let param_type = param_types.get(i).cloned().unwrap_or(ZymbolType::Any);
                    self.env.define_var(&param.name, param_type);
                }

                // Check body
                for stmt in &func.body.statements {
                    self.check_statement(stmt);
                }

                self.lambda_returns = outer_returns;
                self.strong_boundary.pop();
                self.hot_frames.pop();
                self.env.exit_scope();
            }

            // Typed here, where the names are what the program has them be. A
            // second walk after the file asked again, when every block had
            // closed: `? c { r = 1  <~ r }` was refused as an undefined `r`, and
            // `<~ r` above `r = "a"` as a String (GLB-190).
            Statement::Return(ret) => {
                let t = match &ret.value {
                    Some(value) => self.infer_expr(value),
                    None => ZymbolType::Unit,
                };
                if let Some(given) = self.lambda_returns.last_mut() {
                    given.push(t);
                } else if self.strong_boundary.is_empty() && ret.value.is_some() {
                    self.check_exit_status(&t, ret.span);
                }
            }

            Statement::Try(try_stmt) => {
                // Check try block
                self.env.enter_scope();
                for stmt in &try_stmt.try_block.statements {
                    self.check_statement(stmt);
                }
                self.env.exit_scope();

                // Check catch blocks
                for catch in &try_stmt.catch_clauses {
                    self.env.enter_scope();
                    // _err is available in catch blocks
                    self.env.define_var("_err", ZymbolType::Error);
                    for stmt in &catch.block.statements {
                        self.check_statement(stmt);
                    }
                    self.env.exit_scope();
                }

                // Check finally block
                if let Some(finally) = &try_stmt.finally_clause {
                    self.env.enter_scope();
                    for stmt in &finally.block.statements {
                        self.check_statement(stmt);
                    }
                    self.env.exit_scope();
                }
            }

            Statement::Expr(expr_stmt) => {
                // A statement that is only a NAME does nothing, and saying so
                // matters for a reason that is not tidiness (ERROR-ZYB-001).
                //
                // It is the mechanism that made BUG-ZYB-002 silent: when the
                // parse of `d[k]$~ "" v` split in two, the remainder landed in
                // a statement with no effect and vanished. A warning would have
                // shown it where it was written instead of three modules later.
                //
                // Only a bare identifier: an expression with a call in it may be
                // there for its effect, and `arr$+ 4` as a statement is the
                // documented way to modify in place (the rule of the result).
                if let Expr::Identifier(ident) = expr_stmt.expr.unwrap_group() {
                    if !ident.hot {
                        self.warnings.push(
                            Diagnostic::warning(format!(
                                "this statement does nothing: '{}' is read and discarded",
                                ident.name
                            ))
                            .with_span(ident.span)
                            .with_help("remove it, or use it — `>> name ¶` to print it"),
                        );
                    }
                }
                // Decision 19, the other half of the rule of the result: the
                // CONSULTING `$` operators always build and never modify, so
                // discarding one is dead code. COLLECTIONS.md § 1 says so and
                // nothing enforced it — `s$~~["a":"X"]` on its own line ran and
                // changed nothing, in all three engines, with no diagnostic.
                //
                // The operator itself is pure, so this is sound even when a
                // call sits inside it: the call's effect still happens, and the
                // `$#` wrapped around it is still pointless. The warning points
                // at the operator, not at the call.
                if let Some(op) = pure_statement_op(expr_stmt.expr.unwrap_group()) {
                    let help = if op.is_comparison() || matches!(op, BinaryOp::And | BinaryOp::Or) {
                        "to branch on it, write `? condition { … }` — otherwise remove it, or use the result"
                    } else {
                        "remove it, or use the result — assign it, print it, or pass it on"
                    };
                    self.warnings.push(
                        Diagnostic::warning(format!(
                            "this statement does nothing: `{op}` computes a value and it is discarded"
                        ))
                        .with_span(expr_stmt.expr.span())
                        .with_help(help),
                    );
                }
                if let Some(op) = consulting_op_name(expr_stmt.expr.unwrap_group()) {
                    self.warnings.push(
                        Diagnostic::warning(format!(
                            "this statement does nothing: `{op}` builds a value and it is discarded"
                        ))
                        .with_span(expr_stmt.expr.span())
                        .with_help(
                            "remove it, or use the result — assign it, print it, or pass it on",
                        ),
                    );
                }
                self.infer_expr(&expr_stmt.expr);
            }

            Statement::Match(match_stmt) => {
                // A `??` alone on a line whose arms give values throws those
                // values away. It is a property of what is written, not of
                // which arm runs, so it belongs here and not in an engine: the
                // tree-walker used to print it while running, and only when
                // that line was reached (GLB-016).
                if match_stmt.cases.iter().any(|case| case.value.is_some()) {
                    self.warnings.push(
                        Diagnostic::warning("match expression returns values but result is unused")
                            .with_span(match_stmt.span)
                            .with_help(
                                "assign it — `r = ?? v { … }` — or give each arm a block: `pattern => { … }`",
                            ),
                    );
                }
                let scrutinee_type = self.infer_expr(&match_stmt.scrutinee);

                for case in &match_stmt.cases {
                    // Validate pattern type against scrutinee
                    self.check_pattern_type(&case.pattern, &scrutinee_type);

                    // `##Kind(m) =>`: `m` is the message, a String, in this arm only.
                    let bound = case.pattern.bound_name();
                    if let Some(name) = bound {
                        self.env.enter_scope();
                        self.env.define_var(name, ZymbolType::String);
                    }
                    if let Some(value) = &case.value {
                        self.infer_expr(value);
                    }
                    if let Some(block) = &case.block {
                        self.env.enter_scope();
                        for stmt in &block.statements {
                            self.check_statement(stmt);
                        }
                        self.env.exit_scope();
                    }
                    if bound.is_some() {
                        self.env.exit_scope();
                    }
                }
            }

            Statement::DestructureAssign(d) => {
                let value_ty = self.infer_expr(&d.value);
                // The pattern is typed (REFERENCE.md L32): `[ … ]` takes an
                // array, `( … )` a tuple, `#( … )` a dictionary. When the shape
                // of the value is known here, the mismatch is known here too —
                // and the alternative was finding it at the first frame of a
                // game, with no file and no line, which is how klingon_galaxy
                // came to unpack a tuple with `[ … ]` in 38 places.
                //
                // A warning rather than an error, deliberately: the mismatch is
                // catchable with `!?`, and `errors/runtime/destructure_pattern_type.zy`
                // catches it on purpose. Refusing the program would take that
                // away, and this check knows the shape of a value in only some
                // of the places one comes from — a rule that fires sometimes is
                // not one a program can be refused on.
                if let Some((want, got)) = destructure_shape_mismatch(&d.pattern, &value_ty) {
                    self.warnings.push(
                        Diagnostic::warning(format!(
                            "{} pattern requires {}, got {}", want.0, want.1, got))
                            .with_span(d.span)
                            .with_help(format!(
                                "unpack {} with {} — the pattern is typed, and this one fails at run time", got, shape_pattern_for(got)))
                    );
                }
                // Define each bound variable as Any (pattern may bind any type)
                let names: Vec<String> = match &d.pattern {
                    DestructurePattern::Array(items) | DestructurePattern::Positional(items) => {
                        items.iter().filter_map(|item| match item {
                            DestructureItem::Bind(name) | DestructureItem::Rest(name) => Some(name.clone()),
                            DestructureItem::Ignore => None,
                        }).collect()
                    }
                    DestructurePattern::NamedTuple(pairs) => {
                        pairs.iter().map(|(_, var)| var.clone()).collect()
                    }
                };
                for name in names {
                    // Destructuring into a `:=` constant is an ERROR (former
                    // limitation L14: it used to silently overwrite the constant).
                    if self.env.is_constant(&name) {
                        self.errors.push(
                            Diagnostic::error(format!("cannot reassign constant '{}'", name))
                                .with_span(d.span)
                                .with_help("constants declared with ':=' cannot be modified — use a different name in the destructuring pattern")
                        );
                        continue;
                    }
                    self.check_alias_name(&name, d.span, "variable");
                    self.bind(&name, ZymbolType::Any);
                }
            }

            Statement::KeyInput(ki) => {
                // <<| var and <<|? var always produce Char; the modifiers of
                // <<| var, mods are an Int (D-14)
                self.check_alias_name(&ki.variable, ki.span, "variable");
                self.bind(&ki.variable, ZymbolType::Char);
                if let Some(m) = &ki.modifiers {
                    self.check_alias_name(m, ki.span, "variable");
                    self.bind(m, ZymbolType::Int);
                }
            }

            // `>>| { … }` — the alternate screen. Its body is ordinary code and
            // is checked as such.
            //
            // There was no arm here at all, so everything THIS pass does was off
            // inside the block: arity, the collection element rule, the names
            // read from an interpolated string, the range-direction warning.
            // The other passes — `variable_analysis`, `last_use`,
            // `loop_context`, `def_use` — do descend, which is what made the
            // hole hard to see: the unused-variable warnings did come out of a
            // TUI block, so it looked checked (GLB-030). It is the fourth time
            // this shape has appeared: an arm that does not descend turns off
            // EVERY check of its pass, not one.
            //
            // A scope, because `execute_block` pushes one: a name defined inside
            // the block is gone after it, and this pass has to agree.
            Statement::TuiBlock(tb) => {
                self.env.enter_scope();
                for st in &tb.body.statements {
                    self.check_statement(st);
                }
                self.env.exit_scope();
            }

            // `>>~ (row, col) > items` — positioned output. Same hole, and this
            // one is written 539 times across the corpus and the examples: both
            // the slots and the items were expressions nothing looked at.
            Statement::OutputPos(op) => {
                for slot in op.slots.iter().flatten() {
                    self.infer_expr(slot);
                }
                for item in &op.items {
                    self.infer_expr(item);
                }
            }

            // `@~ ms` — the pause. Its duration was an expression nothing looked
            // at either.
            Statement::Sleep(sl) => {
                self.infer_expr(&sl.duration);
            }

            Statement::LifetimeEnd(end) => {
                self.check_lifetime_end(&end.variable_name, end.span);
            }

            // Other statements don't need type checking
            _ => {}
        }
    }

    /// Infer function signature from its body
    /// Returns (parameter_types, return_type)
    fn infer_function_signature(&mut self, func: &FunctionDecl) -> (Vec<ZymbolType>, ZymbolType) {
        // Clear any previous constraints
        self.env.clear_param_constraints();

        // Create a temporary scope for parameter analysis
        self.env.enter_scope();

        // Register parameters with Any type initially
        for param in &func.parameters {
            self.env.define_var(&param.name, ZymbolType::Any);
        }

        // Note which locals are bound to a collection literal before reading
        // the body: a bracket's meaning is decided by its receiver, and the
        // type environment has every local at `Any` at this point.
        self.index_receiver_kinds.clear();
        self.collect_index_receiver_kinds(&func.body);

        // Collect constraints from body usage
        self.collect_constraints_from_block(&func.body, &func.parameters.iter().map(|p| p.name.clone()).collect::<Vec<_>>());
        self.index_receiver_kinds.clear();

        // Define local variables (non-parameter assignments) in scope so return type
        // inference can resolve them. Without this, `<~ local_var` produces a false
        // "undefined variable" error because local vars aren't in scope during pass 2.
        self.define_local_vars_from_block(&func.body);

        // Infer return type from return statements
        // Suppress false "undefined variable" errors that occur because local vars
        // defined in inner scopes may not be fully visible during signature inference.
        // The warnings too: the body is checked in the third pass, and what this
        // one found there was reported twice — `g() { <~ ("a" - 1) }` warned
        // about the `-` two times (GLB-095).
        let errors_before = self.errors.len();
        let warnings_before = self.warnings.len();
        let return_type = self.infer_return_type_from_block(&func.body);
        self.errors.truncate(errors_before);
        self.warnings.truncate(warnings_before);

        // Resolve parameter types from constraints
        let param_types: Vec<ZymbolType> = func.parameters.iter()
            .map(|p| self.env.resolve_param_type(&p.name))
            .collect();

        self.env.exit_scope();

        (param_types, return_type)
    }

    /// Collect type constraints from a block for parameter inference.
    ///
    /// A constraint reaches a parameter only when every path through the body
    /// requires it (GLB-101, decided 2026-10-06). The language is variant: a
    /// function may treat each type its own way —
    ///
    /// ```text
    /// f(v) { t = v#?  ? t[1] == "###" { <~ v + 1 } _? t[1] == "##\"" { <~ v "1" } }
    /// ```
    ///
    /// — and its returns already unify to `Any`. Collecting every branch into
    /// one set, as if all of them ran, refused `f("a")`, the call that function
    /// was written for, while the same dispatch written with `??` was accepted.
    /// So each path keeps what it evaluated, a `<~` closes it, and a parameter
    /// is required to be what all of them agree on.
    ///
    /// Only how the constraints combine changed, not what is read: a block the
    /// collector did not read (`!?`, the block arm of a `??`) still contributes
    /// nothing, and is walked only to see where its paths end. What a path
    /// requires is therefore always part of what was collected before, and this
    /// can drop a refusal but never add one.
    fn collect_constraints_from_block(&mut self, block: &Block, params: &[String]) {
        let paths = self.constraint_paths_of_block(&block.statements, params, PathConstraints::new());
        let every = meet_paths(paths.returned, paths.falls).unwrap_or_default();
        self.env.set_param_constraints(every);
    }

    /// The paths through `stmts`, each starting from what `start` requires.
    fn constraint_paths_of_block(
        &mut self,
        stmts: &[Statement],
        params: &[String],
        start: PathConstraints,
    ) -> ConstraintPaths {
        let mut returned = None;
        let mut here = Some(start);
        for stmt in stmts {
            // Nothing reaches the rest of the block once every path has left it.
            let Some(at) = here.take() else { break };
            let paths = self.constraint_paths_of_statement(stmt, params, at);
            returned = meet_paths(returned, paths.returned);
            here = paths.falls;
        }
        ConstraintPaths { returned, falls: here }
    }

    /// What these expressions require of the parameters, kept apart from the
    /// constraints being inferred.
    fn constraints_of(&mut self, exprs: &[&Expr], params: &[String]) -> PathConstraints {
        let saved = self.env.take_param_constraints();
        for expr in exprs {
            self.collect_constraints_from_expr(expr, params);
        }
        let found = self.env.take_param_constraints();
        self.env.set_param_constraints(saved);
        found
    }

    /// Define all local variable assignments from a block in the current scope.
    /// Used during signature inference so `<~ local_var` doesn't produce false
    /// "undefined variable" errors when local vars aren't yet in scope.
    fn define_local_vars_from_block(&mut self, block: &Block) {
        for stmt in &block.statements {
            match stmt {
                Statement::Assignment(assign)
                    if self.env.lookup_var(&assign.name).is_none() => {
                        self.env.define_var(&assign.name, ZymbolType::Any);
                    }
                Statement::DestructureAssign(d) => {
                    let names: Vec<String> = match &d.pattern {
                        DestructurePattern::Array(items) | DestructurePattern::Positional(items) => {
                            items.iter().filter_map(|item| match item {
                                DestructureItem::Bind(name) | DestructureItem::Rest(name) => Some(name.clone()),
                                DestructureItem::Ignore => None,
                            }).collect()
                        }
                        DestructurePattern::NamedTuple(pairs) => {
                            pairs.iter().map(|(_, var)| var.clone()).collect()
                        }
                    };
                    for name in names {
                        if self.env.lookup_var(&name).is_none() {
                            self.env.define_var(&name, ZymbolType::Any);
                        }
                    }
                }
                Statement::If(if_stmt) => {
                    self.define_local_vars_from_block(&if_stmt.then_block);
                    for branch in &if_stmt.else_if_branches {
                        self.define_local_vars_from_block(&branch.block);
                    }
                    if let Some(else_block) = &if_stmt.else_block {
                        self.define_local_vars_from_block(else_block);
                    }
                }
                Statement::Loop(loop_stmt) => {
                    self.define_local_vars_from_block(&loop_stmt.body);
                }
                Statement::KeyInput(ki) => {
                    if self.env.lookup_var(&ki.variable).is_none() {
                        self.env.define_var(&ki.variable, ZymbolType::Char);
                    }
                    if let Some(m) = &ki.modifiers {
                        if self.env.lookup_var(m).is_none() {
                            self.env.define_var(m, ZymbolType::Int);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// The paths through one statement, starting from what `at` requires.
    fn constraint_paths_of_statement(
        &mut self,
        stmt: &Statement,
        params: &[String],
        at: PathConstraints,
    ) -> ConstraintPaths {
        match stmt {
            Statement::Assignment(assign) => {
                let found = self.constraints_of(&[&assign.value], params);
                ConstraintPaths::through(join_paths(at, found))
            }
            Statement::ConstDecl(const_decl) => {
                let found = self.constraints_of(&[&const_decl.value], params);
                ConstraintPaths::through(join_paths(at, found))
            }
            Statement::Output(output) => {
                let exprs: Vec<&Expr> = output.exprs.iter().collect();
                let found = self.constraints_of(&exprs, params);
                ConstraintPaths::through(join_paths(at, found))
            }
            Statement::Expr(expr_stmt) => {
                let found = self.constraints_of(&[&expr_stmt.expr], params);
                ConstraintPaths::through(join_paths(at, found))
            }
            // A `<~` closes its path.
            Statement::Return(ret) => {
                let found = match &ret.value {
                    Some(value) => self.constraints_of(&[&**value], params),
                    None => PathConstraints::new(),
                };
                ConstraintPaths { returned: Some(join_paths(at, found)), falls: None }
            }
            // The first condition is read on every path through the `?`; a `_?`
            // condition only on the paths that reach it. With no `_`, one path
            // enters no branch at all.
            Statement::If(if_stmt) => {
                let found = self.constraints_of(&[&*if_stmt.condition], params);
                let mut reached = join_paths(at, found);
                let then = self.constraint_paths_of_block(&if_stmt.then_block.statements, params, reached.clone());
                let (mut returned, mut falls) = (then.returned, then.falls);
                for branch in &if_stmt.else_if_branches {
                    let found = self.constraints_of(&[&*branch.condition], params);
                    reached = join_paths(reached, found);
                    let paths = self.constraint_paths_of_block(&branch.block.statements, params, reached.clone());
                    returned = meet_paths(returned, paths.returned);
                    falls = meet_paths(falls, paths.falls);
                }
                match &if_stmt.else_block {
                    Some(else_block) => {
                        let paths = self.constraint_paths_of_block(&else_block.statements, params, reached);
                        returned = meet_paths(returned, paths.returned);
                        falls = meet_paths(falls, paths.falls);
                    }
                    None => falls = meet_paths(falls, Some(reached)),
                }
                ConstraintPaths { returned, falls }
            }
            // The header is read on every path; the body may not run at all, so
            // it requires something only of the paths that return inside it.
            Statement::Loop(loop_stmt) => {
                let mut header: Vec<&Expr> = Vec::new();
                if let Some(condition) = &loop_stmt.condition {
                    header.push(condition);
                }
                if let Some(iterable) = &loop_stmt.iterable {
                    header.push(iterable);
                }
                let found = self.constraints_of(&header, params);
                let reached = join_paths(at, found);
                let body = self.constraint_paths_of_block(&loop_stmt.body.statements, params, reached.clone());
                ConstraintPaths { returned: body.returned, falls: Some(reached) }
            }
            // The scrutinee is read on every path, and each arm is one path. A
            // value arm's value is read and the path goes on: a `??` written as
            // a statement discards it (and warns that it does). A block arm was
            // never read; it still ends the paths that return in it. A value no
            // arm matches fails there — `no pattern matched` — so it is no path,
            // with or without a `_` arm.
            Statement::Match(match_stmt) => {
                let found = self.constraints_of(&[&*match_stmt.scrutinee], params);
                let reached = join_paths(at, found);
                let (mut returned, mut falls) = (None, None);
                for case in &match_stmt.cases {
                    let mut arm = match &case.block {
                        Some(block) => self
                            .constraint_paths_of_block(&block.statements, params, reached.clone())
                            .requiring(&reached),
                        None => ConstraintPaths::through(reached.clone()),
                    };
                    if let Some(value) = &case.value {
                        let found = self.constraints_of(&[value], params);
                        arm.falls = arm.falls.map(|path| join_paths(path, found));
                    }
                    returned = meet_paths(returned, arm.returned);
                    falls = meet_paths(falls, arm.falls);
                }
                ConstraintPaths { returned, falls }
            }
            // Nothing under `!?` is required: a failure anywhere in it goes to a
            // `:!`, which is what writing one is for. A `<~` in it still closes
            // its path, so what follows is not asked of a path that returned.
            Statement::Try(try_stmt) => {
                let body = self
                    .constraint_paths_of_block(&try_stmt.try_block.statements, params, at.clone())
                    .requiring(&at);
                let (mut returned, mut falls) = (body.returned, body.falls);
                for catch in &try_stmt.catch_clauses {
                    let paths = self
                        .constraint_paths_of_block(&catch.block.statements, params, at.clone())
                        .requiring(&at);
                    returned = meet_paths(returned, paths.returned);
                    falls = meet_paths(falls, paths.falls);
                }
                ConstraintPaths { returned, falls }
            }
            // A jump leaves the block; what the loop requires does not depend on
            // it.
            Statement::Break(_) | Statement::Continue(_) => ConstraintPaths { returned: None, falls: None },
            _ => ConstraintPaths::through(at),
        }
    }

    /// Where an Int is expected and a Float came: since `/` always gives a Float
    /// (D-01), the likeliest cause is a division meant to be whole.
    fn int_division_help(got: &ZymbolType, d: Diagnostic) -> Diagnostic {
        if matches!(got, ZymbolType::Float) {
            d.with_help("/ gives a Float; /! divides two Ints and gives an Int")
        } else {
            d
        }
    }

    /// Collect type constraints from an expression
    fn collect_constraints_from_expr(&mut self, expr: &Expr, params: &[String]) {
        match expr {
            Expr::Binary(binary) => {
                // Check if either side is a parameter
                let left_param = self.get_param_name(&binary.left, params);
                let right_param = self.get_param_name(&binary.right, params);

                match binary.op {
                    // Juxtaposition constrains NOTHING. Every value has a
                    // string form — the one `>>` prints — so a parameter that
                    // is juxtaposed can still be an Int, a Float, a Bool, a
                    // Char, an array, a dictionary or an error.
                    //
                    // This used to record `CompatibleWith(String)`, which
                    // resolved the parameter to String and then rejected every
                    // other type at the call site:
                    //
                    //     g(b) { <~ "[" b "]" }
                    //     >> g(42) ¶      // error: argument 1 has type Int
                    //
                    // while `>> "[" n "]" ¶` with the same 42 printed `[42]`
                    // one line away. Both Rust engines refused a correct
                    // program and the browser engine ran it — a divergence
                    // that rejected, rather than mis-ran, so no golden could
                    // see it. Any function that builds a message out of a
                    // number was affected, which is most functions that build
                    // a message. (The report reached this through
                    // GAP-ZYB-007, which blamed juxtaposition in call
                    // arguments; that part was never true.)
                    BinaryOp::Concat => {}
                    // Arithmetic operations constrain parameters to be numeric
                    BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::IntDiv |
                    BinaryOp::Mod | BinaryOp::Pow => {
                        if let Some(param) = left_param {
                            self.env.add_param_constraint(&param, TypeConstraint::Numeric);
                        }
                        if let Some(param) = right_param {
                            self.env.add_param_constraint(&param, TypeConstraint::Numeric);
                        }
                    }
                    // Logical operations constrain their LEFT side to be boolean.
                    // The right side runs only when the left does not decide —
                    // the three engines short-circuit — so it is not on every
                    // path, and by TYP-2 it requires nothing: `f(a, b) { <~ a &&
                    // b }` refused `f(#0, 5)`, which answers #0 (GLB-103).
                    BinaryOp::And | BinaryOp::Or => {
                        if let Some(param) = left_param {
                            self.env.add_param_constraint(&param, TypeConstraint::Boolean);
                        }
                    }
                    // EQUALITY constrains nothing, for the same reason
                    // juxtaposition does not: `==` never coerces. `"5" == 5` is
                    // a legal expression that answers `#0`, and GUIDE.md says so
                    // in as many words, so a parameter compared against a known
                    // type can still be any type at all.
                    //
                    // This used to record `CompatibleWith`, and the result was
                    // the same shape as ERROR-ZYB-005:
                    //
                    //     es_cinco(v) { <~ v == 5 }
                    //     >> es_cinco("hola") ¶   // error: argument 1 has type String
                    //
                    // while `>> ("hola" == 5) ¶` one line away printed `#0`.
                    // Both Rust engines refused a correct program and the
                    // browser engine ran it — a divergence that REJECTS rather
                    // than mis-runs, so neither a golden nor `zyq consensus`
                    // could see it.
                    //
                    // It became unavoidable with `##_`: the predicate everybody
                    // writes is `es_nulo(v) { <~ v == ##_ }`, and the constraint
                    // made it callable only with something already Unit —
                    // useless for the one question it exists to answer.
                    BinaryOp::Eq | BinaryOp::Neq => {}
                    // ORDERING keeps the constraint: `<`, `>`, `<=` and `>=` do
                    // error at run time when a number meets text that is not a
                    // number, so the analyzer is right to say so first.
                    BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge => {
                        if let Some(param) = &left_param {
                            let right_type = self.infer_expr_for_constraint(&binary.right, params);
                            if !matches!(right_type, ZymbolType::Any | ZymbolType::Unknown) {
                                self.env.add_param_constraint(param, TypeConstraint::CompatibleWith(right_type));
                            }
                        }
                        if let Some(param) = &right_param {
                            let left_type = self.infer_expr_for_constraint(&binary.left, params);
                            if !matches!(left_type, ZymbolType::Any | ZymbolType::Unknown) {
                                self.env.add_param_constraint(param, TypeConstraint::CompatibleWith(left_type));
                            }
                        }
                    }
                    _ => {}
                }

                // Recursively collect from children — not from the right side of
                // `&&` and `||`, which is not on every path (GLB-103).
                self.collect_constraints_from_expr(&binary.left, params);
                if !matches!(binary.op, BinaryOp::And | BinaryOp::Or) {
                    self.collect_constraints_from_expr(&binary.right, params);
                }
            }
            Expr::Unary(unary) => {
                let operand_param = self.get_param_name(&unary.operand, params);
                match unary.op {
                    UnaryOp::Neg | UnaryOp::Pos => {
                        if let Some(param) = operand_param {
                            self.env.add_param_constraint(&param, TypeConstraint::Numeric);
                        }
                    }
                    UnaryOp::Not => {
                        if let Some(param) = operand_param {
                            self.env.add_param_constraint(&param, TypeConstraint::Boolean);
                        }
                    }
                }
                self.collect_constraints_from_expr(&unary.operand, params);
            }
            Expr::FunctionCall(call) => {
                // Get the expected parameter types from the function
                if let Expr::Identifier(ident) = call.callable.unwrap_group() {
                    if let Some((expected_params, _)) = self.env.lookup_function(&ident.name).cloned() {
                        for (i, arg) in call.arguments.iter().enumerate() {
                            if let Some(expected_type) = expected_params.get(i) {
                                if let Some(param) = self.get_param_name(arg, params) {
                                    if !matches!(expected_type, ZymbolType::Any | ZymbolType::Unknown) {
                                        self.env.add_param_constraint(&param, TypeConstraint::CompatibleWith(expected_type.clone()));
                                    }
                                }
                            }
                        }
                    }
                }
                for arg in &call.arguments {
                    self.collect_constraints_from_expr(arg, params);
                }
            }
            Expr::Index(index) => {
                // The bracket addresses two different things, and which one
                // decides the index type. A POSITION — in an array, a string or
                // a positional tuple — is an Int; a KEY in a dictionary is a
                // String. So the constraint follows the receiver, and when the
                // receiver's type is not known here, nothing is constrained.
                //
                // It used to be `Exact(Int)` unconditionally, which predates the
                // dictionary having a computed key at all. The effect was that
                // `f(k) { <~ d[k] }` — the shape of every table lookup — had its
                // parameter declared an Int and became uncallable with the very
                // key it was written for, while both engines ran it correctly.
                // Under-constraining is the safe direction: `infer_expr` checks
                // the index against the receiver at the use site anyway.
                if let Some(param) = self.get_param_name(&index.index, params) {
                    if let Some(kind) = self.index_kind_of(&index.array, params) {
                        let ty = match kind {
                            IndexKind::Position => ZymbolType::Int,
                            IndexKind::Key => ZymbolType::String,
                        };
                        self.env.add_param_constraint(&param, TypeConstraint::Exact(ty));
                    }
                }
                self.collect_constraints_from_expr(&index.array, params);
                self.collect_constraints_from_expr(&index.index, params);
            }
            Expr::ArrayLiteral(arr) => {
                for elem in &arr.elements {
                    self.collect_constraints_from_expr(elem, params);
                }
            }
            Expr::CollectionAppend(op) => {
                self.collect_constraints_from_expr(&op.collection, params);
                self.collect_constraints_from_expr(&op.element, params);
            }
            Expr::CollectionContains(op) => {
                self.collect_constraints_from_expr(&op.collection, params);
                self.collect_constraints_from_expr(&op.element, params);
            }
            _ => {}
        }
    }

    /// Which of the two bracket operations this receiver takes, when that can
    /// be told during constraint collection. `None` means it cannot, and
    /// nothing is constrained — an unknown receiver says nothing about its
    /// index, and `infer_expr` still checks the pair at the use site.
    fn index_kind_of(&self, receiver: &Expr, params: &[String]) -> Option<IndexKind> {
        match receiver.unwrap_group() {
            Expr::ArrayLiteral(_) | Expr::Tuple(_) => Some(IndexKind::Position),
            Expr::NamedTuple(_) => Some(IndexKind::Key),
            Expr::Literal(lit) => match lit.value {
                Literal::String(_) | Literal::InterpolatedString(_) => Some(IndexKind::Position),
                _ => None,
            },
            // A parameter is unknown by definition — it is what is being
            // inferred — so it never decides the kind for another parameter.
            Expr::Identifier(id) if !params.contains(&id.name) => {
                self.index_receiver_kinds.get(&id.name).copied().or_else(|| {
                    match self.env.lookup_var(&id.name) {
                        Some(ZymbolType::Array(_))
                        | Some(ZymbolType::String)
                        | Some(ZymbolType::Tuple(_)) => Some(IndexKind::Position),
                        Some(ZymbolType::NamedTuple(_)) => Some(IndexKind::Key),
                        _ => None,
                    }
                })
            }
            _ => None,
        }
    }

    /// Record which body-local names are bound to a collection literal, so a
    /// bracket on one of them can say what its index means. Recurses into the
    /// blocks a local can be written in; a name bound twice to different kinds
    /// is dropped rather than guessed at.
    fn collect_index_receiver_kinds(&mut self, block: &Block) {
        for stmt in &block.statements {
            match stmt {
                Statement::Assignment(assign) => {
                    let kind = match assign.value.unwrap_group() {
                        Expr::ArrayLiteral(_) | Expr::Tuple(_) => Some(IndexKind::Position),
                        Expr::NamedTuple(_) => Some(IndexKind::Key),
                        Expr::Literal(lit) => match lit.value {
                            Literal::String(_) | Literal::InterpolatedString(_) => {
                                Some(IndexKind::Position)
                            }
                            _ => None,
                        },
                        _ => None,
                    };
                    match (kind, self.index_receiver_kinds.get(&assign.name).copied()) {
                        (Some(k), None) => {
                            self.index_receiver_kinds.insert(assign.name.clone(), k);
                        }
                        (Some(k), Some(prev)) if k != prev => {
                            self.index_receiver_kinds.remove(&assign.name);
                        }
                        _ => {}
                    }
                }
                Statement::If(if_stmt) => {
                    self.collect_index_receiver_kinds(&if_stmt.then_block);
                    for branch in &if_stmt.else_if_branches {
                        self.collect_index_receiver_kinds(&branch.block);
                    }
                    if let Some(else_block) = &if_stmt.else_block {
                        self.collect_index_receiver_kinds(else_block);
                    }
                }
                Statement::Loop(loop_stmt) => {
                    self.collect_index_receiver_kinds(&loop_stmt.body);
                }
                _ => {}
            }
        }
    }

    /// Get parameter name if expression is a parameter identifier
    fn get_param_name(&self, expr: &Expr, params: &[String]) -> Option<String> {
        if let Expr::Identifier(ident) = expr {
            if params.contains(&ident.name) {
                return Some(ident.name.clone());
            }
        }
        None
    }

    /// Infer type of expression during constraint collection (simplified)
    fn infer_expr_for_constraint(&self, expr: &Expr, _params: &[String]) -> ZymbolType {
        match expr {
            Expr::Literal(lit) => match &lit.value {
                Literal::Int(_) => ZymbolType::Int,
                Literal::Float(_) => ZymbolType::Float,
                Literal::String(_) | Literal::InterpolatedString(_) => ZymbolType::String,
                Literal::Char(_) => ZymbolType::Char,
                Literal::Bool(_) => ZymbolType::Bool,
                Literal::Unit => ZymbolType::Unit,
            },
            Expr::Identifier(ident) => {
                self.env.lookup_var(&ident.name)
                    .cloned()
                    .unwrap_or(ZymbolType::Any)
            }
            _ => ZymbolType::Any,
        }
    }

    /// Infer return type from a block by examining return statements
    fn infer_return_type_from_block(&mut self, block: &Block) -> ZymbolType {
        let mut return_types: Vec<ZymbolType> = Vec::new();

        for stmt in &block.statements {
            self.collect_return_types(stmt, &mut return_types);
        }

        if return_types.is_empty() {
            ZymbolType::Unit
        } else if return_types.len() == 1 {
            return_types.pop().unwrap()
        } else {
            // Unify multiple return types
            self.unify_types(&return_types)
        }
    }

    /// Collect return types from a statement recursively
    fn collect_return_types(&mut self, stmt: &Statement, return_types: &mut Vec<ZymbolType>) {
        match stmt {
            Statement::Return(ret) => {
                if let Some(value) = &ret.value {
                    let ty = self.infer_expr(value);
                    return_types.push(ty);
                } else {
                    return_types.push(ZymbolType::Unit);
                }
            }
            Statement::If(if_stmt) => {
                for stmt in &if_stmt.then_block.statements {
                    self.collect_return_types(stmt, return_types);
                }
                for branch in &if_stmt.else_if_branches {
                    for stmt in &branch.block.statements {
                        self.collect_return_types(stmt, return_types);
                    }
                }
                if let Some(else_block) = &if_stmt.else_block {
                    for stmt in &else_block.statements {
                        self.collect_return_types(stmt, return_types);
                    }
                }
            }
            Statement::Loop(loop_stmt) => {
                for stmt in &loop_stmt.body.statements {
                    self.collect_return_types(stmt, return_types);
                }
            }
            // An arm's value is not a return: a `??` written as a statement
            // discards it — the three engines do, and the check warns that it
            // does. Read as returns, `f(v) { ?? v { 1 => "a"  _ => "b" } }` was
            // taken to return a String while it returns Unit (GLB-102, decided
            // 2026-10-07). A `<~` inside an arm's block does return.
            Statement::Match(match_stmt) => {
                for case in &match_stmt.cases {
                    if let Some(block) = &case.block {
                        for stmt in &block.statements {
                            self.collect_return_types(stmt, return_types);
                        }
                    }
                }
            }
            Statement::Try(try_stmt) => {
                for stmt in &try_stmt.try_block.statements {
                    self.collect_return_types(stmt, return_types);
                }
                for catch in &try_stmt.catch_clauses {
                    for stmt in &catch.block.statements {
                        self.collect_return_types(stmt, return_types);
                    }
                }
            }
            _ => {}
        }
    }

    /// Check pattern type against scrutinee type
    fn check_pattern_type(&mut self, pattern: &zymbol_ast::Pattern, scrutinee_type: &ZymbolType) {
        use zymbol_ast::Pattern;

        match pattern {
            Pattern::Literal(lit, span) => {
                let pattern_type = match lit {
                    Literal::Int(_) => ZymbolType::Int,
                    Literal::Float(_) => ZymbolType::Float,
                    Literal::String(_) | Literal::InterpolatedString(_) => ZymbolType::String,
                    Literal::Char(_) => ZymbolType::Char,
                    Literal::Bool(_) => ZymbolType::Bool,
                    Literal::Unit => ZymbolType::Unit,
                };

                if !self.types_compatible(&pattern_type, scrutinee_type) {
                    self.errors.push(
                        Diagnostic::error(format!(
                            "pattern type {} does not match scrutinee type {}",
                            pattern_type.name(), scrutinee_type.name()
                        ))
                        .with_span(*span)
                    );
                }
            }

            Pattern::Range(start, end, span) => {
                let start_type = self.infer_expr(start);
                let end_type = self.infer_expr(end);

                // Range patterns should be numeric or char
                if !matches!(start_type, ZymbolType::Int | ZymbolType::Float | ZymbolType::Char | ZymbolType::Any | ZymbolType::Unknown) {
                    self.errors.push(
                        Diagnostic::error(format!(
                            "range pattern start must be Int, Float, or Char, got {}",
                            start_type.name()
                        ))
                        .with_span(start.span())
                    );
                }

                if !self.types_compatible(&start_type, scrutinee_type) {
                    self.errors.push(
                        Diagnostic::error(format!(
                            "range pattern type {} does not match scrutinee type {}",
                            start_type.name(), scrutinee_type.name()
                        ))
                        .with_span(*span)
                    );
                }

                if !self.types_compatible(&start_type, &end_type) {
                    self.warnings.push(
                        Diagnostic::warning(format!(
                            "range start type {} differs from end type {}",
                            start_type.name(), end_type.name()
                        ))
                        .with_span(*span)
                    );
                }
            }

            Pattern::List(patterns, _span) => {
                if let ZymbolType::Array(elem_type) = scrutinee_type {
                    // Structural: check each sub-pattern against element type
                    for p in patterns {
                        self.check_pattern_type(p, elem_type);
                    }
                } else {
                    // Containment: scalar ∈ [p1, p2, ...] — check sub-patterns against scrutinee
                    for p in patterns {
                        self.check_pattern_type(p, scrutinee_type);
                    }
                }
            }

            Pattern::Wildcard(_) => {
                // Wildcard matches any type
            }

            Pattern::Comparison(_, expr, span) => {
                // Comparison patterns work on scalars and strings. `Number` is
                // one of them — Int or Float, not yet decided — and refusing
                // it refused `?? x { < 0 => … }` on any parameter used in
                // arithmetic (GLB-149).
                if !matches!(scrutinee_type,
                    ZymbolType::Int | ZymbolType::Float | ZymbolType::Number | ZymbolType::Char |
                    ZymbolType::String | ZymbolType::Any | ZymbolType::Unknown)
                {
                    self.errors.push(
                        Diagnostic::error(format!(
                            "comparison pattern requires scalar scrutinee, got {}",
                            scrutinee_type.name()
                        ))
                        .with_span(*span)
                    );
                }
                // Infer rhs type but don't report errors here — runtime will catch mismatches
                let _ = self.infer_expr(expr);
            }

            Pattern::Ident(name, span) => {
                // An identifier pattern accepts any scrutinee type — but it is
                // a READ of that name, and it was the one read this pass never
                // looked at (GLB-124): a name that does not exist, or a file
                // variable named from inside a function (MEM-2), passed
                // `check` and then met three answers — the tree-walker failed
                // half way through the output, the VM refused to compile, and
                // zyjs read the variable it must not see.
                let _ = self.infer_expr(&Expr::Identifier(
                    zymbol_ast::IdentifierExpr::new(name.clone(), *span)));
            }

            Pattern::Or(alternatives, _) => {
                // Every alternative must be valid against the same scrutinee type
                for alt in alternatives {
                    self.check_pattern_type(alt, scrutinee_type);
                }
            }

            // `##Kind(m)`: an error of that kind. Any scrutinee may be one — a
            // function that returns a value or an error is the case it is for.
            Pattern::ErrorKind(..) => {}
        }
    }

    /// Check if two types are compatible (for function call validation)
    fn types_compatible(&self, actual: &ZymbolType, expected: &ZymbolType) -> bool {
        Self::types_compatible_static(actual, expected)
    }

    /// The one compatibility relation: an argument against a parameter, an
    /// element against the array's, and a reassignment against what the name
    /// held (`ZymbolType::is_compatible_with`, GLB-104).
    fn types_compatible_static(actual: &ZymbolType, expected: &ZymbolType) -> bool {
        match (actual, expected) {
            // Any/Unknown types are always compatible
            (ZymbolType::Any, _) | (_, ZymbolType::Any) => true,
            (ZymbolType::Unknown, _) | (_, ZymbolType::Unknown) => true,
            // Exact match
            (a, b) if a == b => true,
            // Numeric types are bidirectionally compatible: Int→Float and Float→Int.
            (ZymbolType::Int, ZymbolType::Float) | (ZymbolType::Float, ZymbolType::Int) => true,
            // Number means "Int or Float, undetermined", so it is compatible
            // with either — and with nothing else. That is the whole point of
            // having it: a parameter used in arithmetic still rejects a String.
            (ZymbolType::Number, ZymbolType::Int)
            | (ZymbolType::Number, ZymbolType::Float)
            | (ZymbolType::Int, ZymbolType::Number)
            | (ZymbolType::Float, ZymbolType::Number) => true,
            // Arrays are compatible if element types are compatible
            (ZymbolType::Array(a), ZymbolType::Array(b)) => Self::types_compatible_static(a, b),
            // Tuples are compatible if all elements are compatible
            (ZymbolType::Tuple(a), ZymbolType::Tuple(b)) => {
                a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| Self::types_compatible_static(x, y))
            }
            // Named tuples are compatible if fields match
            (ZymbolType::NamedTuple(a), ZymbolType::NamedTuple(b)) => {
                a.len() == b.len() && a.iter().zip(b.iter()).all(|((na, ta), (nb, tb))| {
                    na == nb && Self::types_compatible_static(ta, tb)
                })
            }
            // Functions are compatible if params and return are compatible
            (ZymbolType::Function(pa, ra), ZymbolType::Function(pb, rb)) => {
                pa.len() == pb.len() &&
                pa.iter().zip(pb.iter()).all(|(a, b)| Self::types_compatible_static(a, b)) &&
                Self::types_compatible_static(ra, rb)
            }
            _ => false,
        }
    }

    /// Unify multiple types into one
    fn unify_types(&self, types: &[ZymbolType]) -> ZymbolType {
        Self::unify_types_static(types)
    }

    fn unify_types_static(types: &[ZymbolType]) -> ZymbolType {
        if types.is_empty() {
            return ZymbolType::Unit;
        }

        let mut unified = types[0].clone();
        for ty in &types[1..] {
            unified = match (&unified, ty) {
                // Same types stay the same
                (a, b) if a == b => unified,
                // Int and Float unify to Float
                (ZymbolType::Int, ZymbolType::Float) | (ZymbolType::Float, ZymbolType::Int) => {
                    ZymbolType::Float
                }
                // Cannot-tell absorbs the rest. `Unknown` used to give way to the
                // other type, so a function whose `<~ i` could not be typed and
                // whose `<~ "a"` could was a function of String, and
                // `[2, f(#1)]` — `[2, 1]` — was refused (GLB-190).
                (ZymbolType::Any | ZymbolType::Unknown, _)
                | (_, ZymbolType::Any | ZymbolType::Unknown) => ZymbolType::Any,
                // Arrays unify element types
                (ZymbolType::Array(a), ZymbolType::Array(b)) => {
                    ZymbolType::Array(Box::new(Self::unify_types_static(&[*a.clone(), *b.clone()])))
                }
                // Different types become Any
                _ => ZymbolType::Any,
            };
        }
        unified
    }

    /// Refuse a `{name}` interpolation of a name that is nothing: not a
    /// variable, a function or a module alias. It used to print `{name}` as
    /// text in all three engines, silently — a misspelt name showed up as its
    /// own spelling — and the author decided it is a static error (GLB-018 A).
    ///
    /// A name that does exist is read like any identifier, so a file variable
    /// interpolated inside a function crosses MEM-2 exactly as `k` alone would —
    /// otherwise `"{k}"` there kept printing `{k}`.
    fn check_interpolated_name(&mut self, name: &str, span: Span) {
        if self.env.lookup_var(name).is_some() {
            self.check_reach_out_of_scope(name, span);
        } else if self.env.lookup_function(name).is_none()
            && !self.module_aliases.contains(name)
        {
            self.errors.push(
                Diagnostic::error(format!("undefined variable '{name}' in string interpolation"))
                    .with_span(span)
                    .with_help("variables must be defined before use; a literal brace is written \\{"),
            );
        }
    }

    /// Read these operands for what `infer_expr` checks in them — a name that
    /// does not exist, an arity, a missing `<~` — when their type decides
    /// nothing. An operand no arm reads is one where every check is off:
    /// `s $/ nada` passed `check` and failed when the line ran (GLB-191).
    fn infer_operands<'a>(&mut self, operands: impl IntoIterator<Item = &'a Expr>) {
        for e in operands {
            self.infer_expr(e);
        }
    }

    /// The steps of `m[i>j]`, each an expression.
    fn infer_path(&mut self, path: &zymbol_ast::NavPath) {
        for step in &path.steps {
            self.infer_expr(&step.index);
            self.infer_operands(step.range_end.as_deref());
        }
    }

    /// The `n` of `#.n|…|`, when it is computed.
    fn infer_precision(&mut self, p: &Precision) {
        if let Precision::Dynamic(e) = p {
            self.infer_expr(e);
        }
    }

    /// Infer the type of an expression
    fn infer_expr(&mut self, expr: &Expr) -> ZymbolType {
        match expr {
            // Grouping parens are transparent
            Expr::Group(group) => self.infer_expr(&group.expr),

            Expr::Literal(lit) => match &lit.value {
                Literal::Int(_) => ZymbolType::Int,
                Literal::Float(_) => ZymbolType::Float,
                Literal::InterpolatedString(s) => {
                    for name in crate::interpolation::interpolated_names(s) {
                        self.check_interpolated_name(&name, lit.span);
                    }
                    ZymbolType::String
                }
                Literal::String(_) => ZymbolType::String,
                Literal::Char(_) => ZymbolType::Char,
                Literal::Bool(_) => ZymbolType::Bool,
                Literal::Unit => ZymbolType::Unit,
            },

            Expr::Identifier(ident) => {
                if let Some(ty) = self.env.lookup_var(&ident.name) {
                    let ty = ty.clone();
                    self.check_reach_out_of_scope(&ident.name, ident.span);
                    ty
                } else if self.env.lookup_function(&ident.name).is_some() {
                    // It's a function reference, return Function type
                    ZymbolType::Any
                } else if self.module_aliases.contains(&ident.name) {
                    // A module alias standing alone. It is not a value (GUIDE
                    // § 2, non-value types): `u.CONST` and `u::f()` reach INTO a
                    // module and are checked where they are parsed, never here.
                    // This arm used to answer `Any` for the alias wherever it
                    // appeared, so `x = u`, `u == u` and a `??` pattern `u =>`
                    // all passed `check` — and then the tree-walker failed at
                    // run time, the VM refused to compile and zyjs ran them
                    // (GLB-125).
                    self.errors.push(
                        Diagnostic::error(format!("'{}' is a module, not a value", ident.name))
                            .with_span(ident.span)
                            .with_help(format!(
                                "a module is reached through its members: {0}::name(…) calls a \
                                 function, {0}.NAME reads a constant", ident.name)));
                    ZymbolType::Unknown
                } else {
                    // Variable not defined - emit error
                    self.errors.push(
                        Diagnostic::error(format!("undefined variable '{}'", ident.name))
                            .with_span(ident.span)
                            .with_help("variables must be defined before use")
                    );
                    ZymbolType::Unknown
                }
            }

            Expr::Binary(binary) => {
                let left_type = self.infer_expr(&binary.left);
                let right_type = self.infer_expr(&binary.right);

                match binary.op {
                    // Juxtaposition concatenation — always produces String
                    BinaryOp::Concat => ZymbolType::String,

                    // Arithmetic operations (numeric only — + does NOT concatenate strings)
                    BinaryOp::Add => {
                        if left_type.is_numeric() && right_type.is_numeric() {
                            if matches!(left_type, ZymbolType::Float) || matches!(right_type, ZymbolType::Float) {
                                ZymbolType::Float
                            } else {
                                ZymbolType::Int
                            }
                        } else {
                            ZymbolType::Any
                        }
                    }
                    BinaryOp::Div => {
                        if !left_type.is_numeric() && !matches!(left_type, ZymbolType::Any | ZymbolType::Unknown) {
                            self.warnings.push(
                                Diagnostic::warning(format!(
                                    "arithmetic operation on non-numeric type: {}",
                                    left_type.name()
                                ))
                                .with_span(binary.left.span())
                            );
                        }
                        // Always, two Ints included (D-01).
                        ZymbolType::Float
                    }
                    // Two Ints give an Int, and nothing else is taken (D-02,
                    // D-11). A Float the inference reaches is refused here, in
                    // the words of the engines.
                    BinaryOp::IntDiv => {
                        let known = |t: &ZymbolType| !matches!(t, ZymbolType::Any | ZymbolType::Unknown);
                        if !left_type.is_numeric() && known(&left_type) {
                            self.warnings.push(
                                Diagnostic::warning(format!(
                                    "arithmetic operation on non-numeric type: {}",
                                    left_type.name()
                                ))
                                .with_span(binary.left.span())
                            );
                        } else if [&left_type, &right_type].iter().any(|t| matches!(t, ZymbolType::Float)) {
                            let side = if matches!(left_type, ZymbolType::Float) { &binary.left } else { &binary.right };
                            self.errors.push(
                                Diagnostic::error("/! requires Int operands, got Float".to_string())
                                    .with_span(side.span())
                                    .with_help("use / to divide a Float, or ##! to truncate it first")
                            );
                        }
                        ZymbolType::Int
                    }
                    BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Mod | BinaryOp::Pow => {
                        if !left_type.is_numeric() && !matches!(left_type, ZymbolType::Any | ZymbolType::Unknown) {
                            self.warnings.push(
                                Diagnostic::warning(format!(
                                    "arithmetic operation on non-numeric type: {}",
                                    left_type.name()
                                ))
                                .with_span(binary.left.span())
                            );
                        }
                        if matches!(left_type, ZymbolType::Float) || matches!(right_type, ZymbolType::Float) {
                            ZymbolType::Float
                        } else {
                            ZymbolType::Int
                        }
                    }

                    // Comparison operations
                    BinaryOp::Eq | BinaryOp::Neq | BinaryOp::Lt | BinaryOp::Le |
                    BinaryOp::Gt | BinaryOp::Ge => ZymbolType::Bool,

                    // Logical operations
                    BinaryOp::And | BinaryOp::Or => {
                        if !matches!(left_type, ZymbolType::Bool | ZymbolType::Any | ZymbolType::Unknown) {
                            self.warnings.push(
                                Diagnostic::warning(format!(
                                    "logical operation on non-boolean type: {}",
                                    left_type.name()
                                ))
                                .with_span(binary.left.span())
                            );
                        }
                        ZymbolType::Bool
                    }

                    // Range
                    BinaryOp::Range => ZymbolType::Array(Box::new(ZymbolType::Int)),

                    // Other
                    BinaryOp::Pipe | BinaryOp::Comma => ZymbolType::Any,

                    // Unreachable — Concat handled above, but needed for exhaustiveness
                    // (already matched in first arm)
                }
            }

            Expr::Unary(unary) => {
                let operand_type = self.infer_expr(&unary.operand);
                match unary.op {
                    UnaryOp::Neg | UnaryOp::Pos => {
                        if !operand_type.is_numeric() && !matches!(operand_type, ZymbolType::Any | ZymbolType::Unknown) {
                            self.warnings.push(
                                Diagnostic::warning(format!(
                                    "unary {} on non-numeric type: {}",
                                    if matches!(unary.op, UnaryOp::Neg) { "-" } else { "+" },
                                    operand_type.name()
                                ))
                                .with_span(unary.operand.span())
                            );
                        }
                        operand_type
                    }
                    UnaryOp::Not => {
                        if !matches!(operand_type, ZymbolType::Bool | ZymbolType::Any | ZymbolType::Unknown) {
                            self.warnings.push(
                                Diagnostic::warning(format!(
                                    "logical not on non-boolean type: {}",
                                    operand_type.name()
                                ))
                                .with_span(unary.operand.span())
                            );
                        }
                        ZymbolType::Bool
                    }
                }
            }

            Expr::ArrayLiteral(arr) => {
                if arr.elements.is_empty() {
                    ZymbolType::Array(Box::new(ZymbolType::Any))
                } else {
                    let first_type = self.infer_expr(&arr.elements[0]);
                    let mut mixed = false;
                    let mut all_determined = first_type.is_determined();

                    for (i, elem) in arr.elements.iter().skip(1).enumerate() {
                        let elem_type = self.infer_expr(elem);
                        all_determined &= elem_type.is_determined();
                        if !self.types_compatible(&elem_type, &first_type) {
                            mixed = true;
                            // `#[…]` declares the mix, so there is nothing to
                            // report. `[…]` is homogeneous and gets checked —
                            // decision 15 of Divergente_ES/forma/README.md.
                            if !arr.declared_mixed {
                                self.errors.push(
                                    Diagnostic::error(format!(
                                        "array element {} has type {}, but expected {} (same as first element)",
                                        i + 2, elem_type.name(), first_type.name()
                                    ))
                                    .with_span(elem.span())
                                    .with_help("all array elements must have the same type — write `#[…]` if the mix is deliberate")
                                );
                            }
                        }
                    }

                    // Decision 18: a `#[…]` that turns out homogeneous is the
                    // escape hatch being used where it is not needed. This is
                    // the vaccine against what happened to `Object` in Java and
                    // `any` in TypeScript — an opt-out of the type discipline
                    // that exists gets used, and the warning keeps it in its
                    // place, with the same mechanism that already flags an
                    // unused variable.
                    // Only when every element's type is decided: an undecided
                    // one is compatible with everything, so `#[f(1), "x"]` was
                    // "not mixed" and warned "every element is Any" — a claim
                    // the analyser could not make, over a mix that is real at
                    // run time (Depurando_GO.md DG-07). zyjs already asked for
                    // every kind to be known before warning.
                    if arr.declared_mixed && !mixed && all_determined {
                        self.warnings.push(
                            Diagnostic::warning(format!(
                                "this `#[…]` has no mixed types: every element is {}",
                                first_type.name()
                            ))
                            .with_span(arr.span)
                            .with_help("use `[…]` — `#[…]` is for declaring a mix that is deliberate")
                        );
                    }

                    // Same type either way. A declared mix has an open element
                    // type; a checked array has the type of its first element.
                    if arr.declared_mixed {
                        ZymbolType::Array(Box::new(ZymbolType::Any))
                    } else {
                        ZymbolType::Array(Box::new(first_type))
                    }
                }
            }

            Expr::Tuple(tuple) => {
                let types: Vec<ZymbolType> = tuple.elements.iter()
                    .map(|e| self.infer_expr(e))
                    .collect();
                ZymbolType::Tuple(types)
            }

            Expr::NamedTuple(named) => {
                let fields: Vec<(String, ZymbolType)> = named.fields.iter()
                    .map(|(name, expr)| (name.clone(), self.infer_expr(expr)))
                    .collect();
                ZymbolType::NamedTuple(fields)
            }

            Expr::Index(index) => {
                let array_type = self.infer_expr(&index.array);
                let index_type = self.infer_expr(&index.index);

                // Validate index type — Bool is excluded here intentionally:
                // arr[bool_value] is a runtime error catchable by !? (BUG-NEW-02 fix)
                // Number is accepted: it means "Int or Float, undetermined",
                // and rejecting it would flag every index computed from an
                // untyped parameter. A value that really is a Float at runtime
                // is still caught there.
                // A String index is how a dictionary is addressed — `d["k"]`
                // and `d[clave]` — so it is only wrong when the receiver is
                // known to be something else. Decision 7 made the named tuple
                // the dictionary; before it, this check was what made a computed
                // key impossible (DM-09).
                let string_key_ok = matches!(index_type, ZymbolType::String)
                    && !matches!(array_type, ZymbolType::Array(_) | ZymbolType::String);
                if !string_key_ok && !matches!(
                    index_type,
                    ZymbolType::Int
                        | ZymbolType::Bool
                        | ZymbolType::Any
                        | ZymbolType::Unknown
                        | ZymbolType::Number
                ) {
                    self.errors.push(Self::int_division_help(&index_type,
                        Diagnostic::error(format!(
                            "array index must be Int, got {}",
                            index_type.name()
                        ))
                        .with_span(index.index.span())
                    ));
                }

                match array_type {
                    ZymbolType::Array(elem) => *elem,
                    ZymbolType::String => ZymbolType::Char,
                    ZymbolType::Tuple(types) => {
                        // Try to get index as literal for static validation (indices are 1-based)
                        if let Expr::Literal(lit) = index.index.unwrap_group() {
                            if let Literal::Int(i) = &lit.value {
                                if *i > 0 {
                                    let idx = (*i as usize) - 1; // convert 1-based to 0-based
                                    if idx >= types.len() {
                                        self.errors.push(
                                            Diagnostic::error(format!(
                                                "tuple index {} is out of bounds (tuple has {} elements)",
                                                i, types.len()
                                            ))
                                            .with_span(index.index.span())
                                        );
                                        return ZymbolType::Any;
                                    }
                                    if let Some(ty) = types.get(idx) {
                                        return ty.clone();
                                    }
                                }
                            }
                        }
                        ZymbolType::Any
                    }
                    ZymbolType::NamedTuple(_) => {
                        // Named tuples can be indexed too
                        ZymbolType::Any
                    }
                    _ => ZymbolType::Any,
                }
            }

            Expr::MemberAccess(member) => {
                // `m.nada` — a constant the module does not export. The words
                // are the ones all three engines gave when the line ran.
                if !member.is_module_access {
                    if let Expr::Identifier(alias) = member.object.unwrap_group() {
                        if let Some(exports) = self.exports_of_alias(&alias.name, false) {
                            if !exports.constants.contains(&member.field) {
                                let available = if exports.constants.is_empty() {
                                    "none".to_string()
                                } else {
                                    exports.constants.iter().cloned().collect::<Vec<_>>().join(", ")
                                };
                                let mut diag = Diagnostic::error(format!(
                                    "Module '{}' has no constant '{}'. Available constants: {}",
                                    alias.name, member.field, available
                                ))
                                .with_span(member.span);
                                // A function read with `.` — the words `std/`
                                // gives the same slip.
                                if exports.functions.contains(&member.field) {
                                    diag = diag.with_help(format!(
                                        "call it with '::': {}::{}(…)", alias.name, member.field
                                    ));
                                }
                                self.errors.push(diag);
                                return ZymbolType::Unknown;
                            }
                        }
                    }
                }
                let obj_type = if self.is_bare_module_alias(&member.object) {
                    ZymbolType::Any
                } else {
                    self.infer_expr(&member.object)
                };
                match obj_type {
                    ZymbolType::NamedTuple(fields) => {
                        fields.iter()
                            .find(|(name, _)| name == &member.field)
                            .map(|(_, ty)| ty.clone())
                            .unwrap_or(ZymbolType::Unknown)
                    }
                    _ => ZymbolType::Any,
                }
            }

            Expr::FunctionCall(call) => {
                // What is called, when it is not a name: `(b -> x + b)(a)`,
                // `f(1)(2)`, `ops[i](a)`. Not visited, nothing inside it was
                // checked, and the VM read the file's `x` from a function
                // (GLB-169).
                let named = match call.callable.unwrap_group() {
                    Expr::Identifier(_) => true,
                    Expr::MemberAccess(m) => {
                        m.is_module_access || self.is_bare_module_alias(&m.object)
                    }
                    _ => false,
                };
                if !named {
                    self.infer_expr(&call.callable);
                }

                // Infer argument types
                let arg_types: Vec<ZymbolType> = call.arguments.iter()
                    .map(|arg| self.infer_expr(arg))
                    .collect();

                // Try to get function signature
                if let Expr::Identifier(ident) = call.callable.unwrap_group() {
                    // Inside a function or a lambda a name of its own hides the
                    // function of the file (MEM-2): `g() { f = x -> x + 1  <~ f(2) }`
                    // calls the lambda, and was checked against `f(a, b)`.
                    if self.env.var_depth(&ident.name).is_some() {
                        if !self.crosses_strong_boundary(&ident.name) {
                            return ZymbolType::Any;
                        }
                        // Calling a lambda is reading the variable that holds it,
                        // and one of the file is out of reach (MEM-2, decided
                        // 2026-12-29): `xs$> dbl` and `a |> dbl` were refused
                        // here and `dbl(a)` was not.
                        if self.env.lookup_function(&ident.name).is_none() {
                            self.check_reach_out_of_scope(&ident.name, ident.span);
                            return ZymbolType::Any;
                        }
                    }
                    self.check_output_arguments(&ident.name, &call.arguments);
                    let slots = self.output_slots.get(&ident.name).cloned();
                    // A locally declared function always has a known signature:
                    // no slots recorded means it declares no output parameter.
                    if self.env.lookup_function(&ident.name).is_some() {
                        self.check_out_marks(&ident.name, Some(slots.as_deref().unwrap_or(&[])), call);
                    }
                    if let Some((param_types, ret_type)) = self.env.lookup_function(&ident.name).cloned() {
                        // Validate argument count
                        if arg_types.len() != param_types.len() {
                            self.errors.push(
                                Diagnostic::error(format!(
                                    "function '{}' expects {} argument(s), but {} were provided",
                                    ident.name, param_types.len(), arg_types.len()
                                ))
                                .with_span(call.span)
                                // The parameters as the declaration writes them,
                                // decided 2026-09-25 (GLB-040). It printed the
                                // INFERRED types — `g(Number, Number)`, `g(Any,
                                // Any)` — which are not Zymbol's type names and
                                // which zyjs, with no inference, could not give.
                                .with_help(format!(
                                    "expected signature: {}({})",
                                    ident.name,
                                    self.param_lists.get(&ident.name).map(String::as_str).unwrap_or("")
                                ))
                            );
                        } else {
                            // Validate argument types
                            for (i, (arg_type, param_type)) in arg_types.iter().zip(param_types.iter()).enumerate() {
                                if !self.types_compatible(arg_type, param_type) {
                                    self.errors.push(
                                        Diagnostic::error(format!(
                                            "argument {} has type {}, but function '{}' expects {}",
                                            i + 1, arg_type.name(), ident.name, param_type.name()
                                        ))
                                        .with_span(call.arguments[i].span())
                                    );
                                }
                            }
                        }
                        return ret_type;
                    }

                    // Callable is a bare identifier that is not a known function.
                    // It is only valid if it names a variable holding a lambda, a
                    // module alias; otherwise the function
                    // does not exist (e.g. calling `cos(x)` without `math::cos`).
                    if self.env.lookup_var(&ident.name).is_none()
                        && !self.module_aliases.contains(&ident.name)
                    {
                        self.errors.push(
                            Diagnostic::error(format!("undefined function: '{}'", ident.name))
                                .with_span(call.span)
                                .with_help("functions must be defined before use, or imported with a module alias (e.g. `math::cos`)")
                        );
                        return ZymbolType::Unknown;
                    }
                }

                // `alias::func(...)` — same check as above, against the arity
                // table the caller supplied. Without a table, or for a name the
                // module does not export (reported separately), nothing is said.
                if let Expr::MemberAccess(access) = call.callable.unwrap_group() {
                    // `m::nada()`, and `m.nada()` which calls the same way: a
                    // function the module does not export (ZYVM-008).
                    if let Expr::Identifier(alias) = access.object.unwrap_group() {
                        if let Some(exports) = self.exports_of_alias(&alias.name, access.is_module_access) {
                            if !exports.functions.contains(&access.field) {
                                let mut diag = Diagnostic::error(format!(
                                    "module '{}' does not export function '{}'",
                                    alias.name, access.field
                                ))
                                .with_span(call.span);
                                if exports.constants.contains(&access.field) {
                                    diag = diag.with_help(format!(
                                        "read it with '.': {}.{}", alias.name, access.field
                                    ));
                                }
                                self.errors.push(diag);
                                return ZymbolType::Unknown;
                            }
                        }
                    }
                    if access.is_module_access {
                        if let Expr::Identifier(alias) = access.object.unwrap_group() {
                            // The call-site output mark, checked against the module's
                            // signature exactly as a bare call's is. A module whose
                            // arity is unknown is also unchecked here — the signature
                            // is not known, so neither is the right answer.
                            if self.module_arities.get(&alias.name)
                                .is_some_and(|m| m.contains_key(&access.field))
                            {
                                let slots = self.module_out_slots
                                    .get(&alias.name)
                                    .and_then(|m| m.get(&access.field))
                                    .cloned()
                                    .unwrap_or_default();
                                let name = format!("{}::{}", alias.name, access.field);
                                self.check_out_marks(&name, Some(&slots), call);
                            }
                            if let Some(expected) = self
                                .module_arities
                                .get(&alias.name)
                                .and_then(|module| module.get(&access.field))
                                .copied()
                            {
                                // A variadic function (-1) takes any number.
                                if expected >= 0 && arg_types.len() != expected as usize {
                                    self.errors.push(
                                        Diagnostic::error(format!(
                                            "function '{}::{}' expects {} argument(s), but {} were provided",
                                            alias.name, access.field, expected, arg_types.len()
                                        ))
                                        .with_span(call.span)
                                    );
                                }
                            }
                        }
                    }
                }

                ZymbolType::Any
            }

            Expr::Lambda(lambda) => {
                // Create function type from lambda structure
                // Without context, parameters are Any
                let param_types: Vec<ZymbolType> = lambda.params.iter()
                    .map(|_| ZymbolType::Any)
                    .collect();

                // Enter a new scope and define lambda parameters so that
                // identifier lookups inside the body don't produce false
                // "undefined variable" errors.
                self.env.enter_scope();
                // MEM-6, 2026-09-13: a lambda is a LIGHT environment, so it
                // opens no boundary of its own. What that buys is that the
                // isolation is INHERITED rather than excepted:
                //
                //   · written at file level, it reads the file — it IS the
                //     file's scope, exactly as a `?` block is;
                //   · written inside a function, it reads that function, and the
                //     function cannot read the file, so neither can the lambda.
                //
                // Nothing is global to it at any depth, and MEM-2 needs no
                // exception to say so. Its parameters stay explicit and are the
                // only thing it declares — the same contract a `@` iterator has.
                for param in &lambda.params {
                    self.env.define_var(param, ZymbolType::Any);
                }
                self.lambda_floor.push(self.env.current_scope());
                self.hot_frames.push(vec![self.env.current_scope()]);

                // Infer return type from body
                let return_type = match &lambda.body {
                    zymbol_ast::LambdaBody::Expr(expr) => self.infer_expr(expr),
                    zymbol_ast::LambdaBody::Block(block) => {
                        // ZYTW-001. `infer_return_type_from_block` collects
                        // return types and nothing else; the checks live in
                        // `check_statement`, so a block body has to be walked
                        // for them too. Without this, NOTHING semantic inside a
                        // `-> { … }` was checked: an undefined name, a call with
                        // the wrong arity and a missing `<~` mark were all
                        // silent, while the same code one bracket to the left
                        // was refused. Only the parser's own refusals got
                        // through, which is why `m[i][j]` still failed and made
                        // the hole look smaller than it was.
                        //
                        // Same shape as the `$` operand arms below, and found
                        // the same way: a place `infer_expr`/`check_statement`
                        // does not visit is a place where every check is off.
                        self.lambda_returns.push(Vec::new());
                        for stmt in &block.statements {
                            self.check_statement(stmt);
                        }
                        let given = self.lambda_returns.pop().unwrap_or_default();
                        self.unify_types(&given)
                    }
                };

                self.lambda_floor.pop();
                self.hot_frames.pop();
                self.env.exit_scope();

                ZymbolType::Function(param_types, Box::new(return_type))
            }

            Expr::Range(r) => {
                // The loop reads its own iterable without coming through here,
                // so reaching this arm means the range is somewhere it cannot
                // be (D4).
                self.errors.push(
                    Diagnostic::error("ranges can only be used in for-each loops")
                        .with_span(r.span)
                        .with_help("write '@ name:a..b { … }'; a range is not a value"),
                );
                ZymbolType::Array(Box::new(ZymbolType::Int))
            }

            // Collection operations
            //
            // Every arm below must INFER ITS OPERANDS even when it does not need
            // their types, because `infer_expr` is what performs the checks:
            // "is this name defined", "does this call have the right number of
            // arguments", "is its `<~` marked". Three arms here used to match
            // `(_)` and return a type without descending, so everything written
            // inside a `$#`, `$?` or `$??` operand went unchecked —
            // `noexiste$#` was silent, `g(1,2,3)$#` was silent, and so was a
            // qualified call missing its output mark.
            //
            // Found by validating against Chaturanga, whose alpha-beta test
            // writes `(नि::वैधचालाः(मातस्थितिः, 2))$#`: the browser engine refused
            // the file and both Rust engines accepted it, and the browser engine
            // was the one that was right.
            Expr::CollectionLength(op) => {
                self.infer_expr(&op.collection);
                ZymbolType::Int
            }
            Expr::CollectionAppend(op) => {
                let collection_type = self.infer_expr(&op.collection);
                let element_type = self.infer_expr(&op.element);
                self.check_element_fits("append", &collection_type, &element_type, op.element.span());
                // Appending to an array that does not yet know what it holds
                // teaches it: `a = []` then `a = a $+ (1, 2)` is an array of
                // tuples, and `a[1]` is a tuple. That is how every one of these
                // programs builds a collection — the literal-of-tuples form the
                // inference already understood is the rare one — so without
                // this the shape of an element is never known and the check
                // above finds nothing outside a test.
                refine_element(collection_type, element_type)
            }
            // `$+[i]` puts an element INTO an array, so it is checked like `$+`
            // (L46). Until v0.0.9 only the literal and `$+` were checked, so
            // three of the four edit operations could turn a `[…]` heterogeneous
            // with nobody declaring it — and `#?` then answered `##[`, a list
            // nobody wrote. `[…]` is homogeneous AND CHECKED, or it is only
            // homogeneous when you write it.
            Expr::CollectionInsert(op) => {
                let collection_type = self.infer_expr(&op.collection);
                let element_type = self.infer_expr(&op.element);
                self.infer_expr(&op.index);
                self.check_element_fits("insert", &collection_type, &element_type, op.element.span());
                collection_type
            }
            Expr::CollectionRemoveValue(op) => {
                let collection_type = self.infer_expr(&op.collection);
                self.infer_expr(&op.value);
                collection_type
            }
            Expr::CollectionRemoveAll(op) => {
                let collection_type = self.infer_expr(&op.collection);
                self.infer_expr(&op.value);
                collection_type
            }
            Expr::CollectionRemoveAt(op) => {
                let collection_type = self.infer_expr(&op.collection);
                self.infer_expr(&op.index);
                collection_type
            }
            Expr::CollectionRemoveRange(op) => {
                let collection_type = self.infer_expr(&op.collection);
                self.infer_operands([&op.start, &op.end].into_iter().flatten().map(|e| &**e));
                collection_type
            }
            Expr::CollectionContains(op) => {
                self.infer_expr(&op.collection);
                self.infer_expr(&op.element);
                ZymbolType::Bool
            }
            Expr::CollectionFindAll(op) => {
                self.infer_expr(&op.collection);
                self.infer_expr(&op.value);
                ZymbolType::Array(Box::new(ZymbolType::Int))
            }
            Expr::CollectionUpdate(op) => {
                // target is IndexExpr(collection[index]) — return the collection type,
                // not the element type (which would cause false type-mismatch warnings
                // on `arr[i] = val` desugared as `arr = arr[i]$~ val`).
                let collection_type = match op.target.unwrap_group() {
                    Expr::Index(idx_expr) => self.infer_expr(&idx_expr.array),
                    // `d.k$~ v` is the same write as `d["k"]$~ v`, so it yields
                    // the RECEIVER's type too. Inferring the target would give
                    // the field's, and the desugared `d = d.k$~ v` then warned
                    // that a dictionary was being assigned an Int.
                    Expr::MemberAccess(ma) if !ma.is_module_access => self.infer_expr(&ma.object),
                    _ => self.infer_expr(&op.target),
                };
                // `[i]$~ v` writes an element, so the element has to fit (L46).
                // A multi-step navigation (`m[i>j]$~ v`) reaches inside a nested
                // array and the outer type says nothing about what lands there,
                // so only the single-step form is decided here.
                // A single-step `arr[i]$~ v` writes an element of `arr`, so the
                // value has to fit. A multi-step navigation (`m[i>j]$~ v`) is a
                // different node, and the outer type says nothing about what
                // lands inside — so it is not decided here.
                let value_type = self.infer_expr(&op.value);
                if let Expr::Index(at) = op.target.unwrap_group() {
                    self.infer_expr(&at.index);
                    self.check_element_fits("write", &collection_type, &value_type, op.value.span());
                }
                collection_type
            }
            Expr::CollectionSlice(op) => {
                let collection_type = self.infer_expr(&op.collection);
                self.infer_operands([&op.start, &op.end].into_iter().flatten().map(|e| &**e));
                collection_type
            }
            Expr::CollectionMap(op) => {
                let collection_type = self.infer_expr(&op.collection);
                let lambda_type = self.infer_expr(&op.lambda);

                // Validate lambda
                if let ZymbolType::Function(params, ret) = &lambda_type {
                    if params.len() != 1 {
                        self.errors.push(
                            Diagnostic::error(format!(
                                "map lambda must have exactly 1 parameter, got {}",
                                params.len()
                            ))
                            .with_span(op.lambda.span())
                        );
                    }

                    // Result type is array of lambda return type
                    ZymbolType::Array(ret.clone())
                } else if !matches!(lambda_type, ZymbolType::Any | ZymbolType::Unknown) {
                    self.errors.push(
                        Diagnostic::error(format!(
                            "map operation requires a lambda, got {}",
                            lambda_type.name()
                        ))
                        .with_span(op.lambda.span())
                    );
                    collection_type
                } else {
                    collection_type
                }
            }

            Expr::CollectionFilter(op) => {
                let collection_type = self.infer_expr(&op.collection);
                let lambda_type = self.infer_expr(&op.lambda);

                // Validate lambda
                if let ZymbolType::Function(params, ret) = &lambda_type {
                    if params.len() != 1 {
                        self.errors.push(
                            Diagnostic::error(format!(
                                "filter lambda must have exactly 1 parameter, got {}",
                                params.len()
                            ))
                            .with_span(op.lambda.span())
                        );
                    }

                    // Filter lambda must return Bool
                    if !matches!(**ret, ZymbolType::Bool | ZymbolType::Any | ZymbolType::Unknown) {
                        self.warnings.push(
                            Diagnostic::warning(format!(
                                "filter lambda should return Bool, got {}",
                                ret.name()
                            ))
                            .with_span(op.lambda.span())
                        );
                    }
                } else if !matches!(lambda_type, ZymbolType::Any | ZymbolType::Unknown) {
                    self.errors.push(
                        Diagnostic::error(format!(
                            "filter operation requires a lambda, got {}",
                            lambda_type.name()
                        ))
                        .with_span(op.lambda.span())
                    );
                }

                // Result type is same as collection type
                collection_type
            }

            Expr::CollectionReduce(op) => {
                let _collection_type = self.infer_expr(&op.collection);
                let initial_type = self.infer_expr(&op.initial);
                let lambda_type = self.infer_expr(&op.lambda);

                // Validate lambda
                if let ZymbolType::Function(params, ret) = &lambda_type {
                    if params.len() != 2 {
                        self.errors.push(
                            Diagnostic::error(format!(
                                "reduce lambda must have exactly 2 parameters (acc, elem), got {}",
                                params.len()
                            ))
                            .with_span(op.lambda.span())
                        );
                    }

                    // Result type is lambda return type (should match initial)
                    if !self.types_compatible(&initial_type, ret) {
                        self.warnings.push(
                            Diagnostic::warning(format!(
                                "reduce initial value ({}) may be incompatible with lambda return ({})",
                                initial_type.name(), ret.name()
                            ))
                            .with_span(op.initial.span())
                        );
                    }

                    *ret.clone()
                } else if !matches!(lambda_type, ZymbolType::Any | ZymbolType::Unknown) {
                    self.errors.push(
                        Diagnostic::error(format!(
                            "reduce operation requires a lambda, got {}",
                            lambda_type.name()
                        ))
                        .with_span(op.lambda.span())
                    );
                    initial_type
                } else {
                    initial_type
                }
            }

            Expr::CollectionSortAsc(op) | Expr::CollectionSortDesc(op) | Expr::CollectionSortCustom(op) => {
                // Sorting reorders; it does not retype. Answering
                // `Array(Unknown)` made `arr$^+` warn that `[Int]` had been
                // assigned `[?]` — a false diagnostic on the documented way to
                // sort in place, and one the browser engine did not emit.
                let collection_type = self.infer_expr(&op.collection);
                if let Some(ref cmp) = op.comparator {
                    let _cmp_type = self.infer_expr(cmp);
                }
                collection_type
            }

            // String operations
            Expr::StringRepeat(op) => {
                self.infer_operands([&*op.string, &*op.count]);
                // A Char repeated is a String too (D-27).
                ZymbolType::String
            }
            Expr::StringReplace(op) => {
                self.infer_operands([&*op.string, &*op.pattern, &*op.replacement]);
                self.infer_operands(op.count.as_deref());
                ZymbolType::String
            }
            Expr::StringSplit(op) => {
                self.infer_operands([&*op.string, &*op.delimiter]);
                ZymbolType::Array(Box::new(ZymbolType::String))
            }
            Expr::ConcatBuild(op) => {
                // Type depends on base: String base → String, Array base → Array
                let base_type = self.infer_expr(&op.base);
                if let ZymbolType::Array(_) = &base_type {
                    // Every item joins the array, so every item has to fit (L46).
                    for item in &op.items {
                        let item_type = self.infer_expr(item);
                        self.check_element_fits("append", &base_type, &item_type, item.span());
                    }
                    // The base's type, not `[Any]`: every item was just checked
                    // to fit it, so widening here contradicted the check one
                    // line above and made `a$++ 7 8` warn that `[Int]` had been
                    // assigned `[Any]`.
                    base_type
                } else {
                    for item in &op.items {
                        self.infer_expr(item);
                    }
                    // Only a text is known to give a text. Of a value nothing is
                    // known of — a call's — this said String, and `x = mk(3)`,
                    // `x$++ 7 8`, `?? x[1] { 1 => … }` was refused (GLB-187).
                    if base_type == ZymbolType::String { base_type } else { ZymbolType::Unknown }
                }
            }

            // The operand is code like any other: answering the cast's type
            // without inferring it let a wrong arity, an undefined name or a
            // missing `<~` inside `###`/`##.`/`##!` pass unchecked (GLB-112).
            Expr::NumericCast(op) => {
                let operand = self.infer_expr(&op.expr);
                // `##!` took a Char until v0.0.11 and answered its code; the
                // code is `#|c|` since D-25. Refused before it runs when the
                // operand is known to be a character.
                if op.kind == CastKind::ToIntTrunc && operand == ZymbolType::Char {
                    self.errors.push(
                        Diagnostic::error("'##!' does not take a Char since v0.0.12: it truncates a Float")
                            .with_span(op.span)
                            .with_help("a character becomes its code with #|c|, and a code its character with |n|"),
                    );
                }
                // A String is refused by all three casts when it runs, every
                // time, and the form that reads one as a number is `#|text|`
                // (GAP-ZYE-008): said before it runs when the operand is known
                // to be text, as the Char above is.
                if operand == ZymbolType::String {
                    let sym = match op.kind {
                        CastKind::ToFloat => "##.",
                        CastKind::ToIntRound => "###",
                        CastKind::ToIntTrunc => "##!",
                    };
                    self.errors.push(
                        Diagnostic::error(format!("'{sym}' requires a numeric value, got String"))
                            .with_span(op.span)
                            .with_help("to read a text as a number, write #|text|"),
                    );
                }
                match op.kind {
                    CastKind::ToFloat => ZymbolType::Float,
                    CastKind::ToIntRound | CastKind::ToIntTrunc => ZymbolType::Int,
                }
            }

            // Data operations
            // `#|s|` gives an Int or a Float when the text is a number, and the
            // text itself when it is not — which is only known when it runs, so
            // it cannot be told: Any, as the input `<< #|v|` is (GLB-098).
            // Float refused `a[#|"2"|]` as an index — GO/集計.zy, eight times —
            // while zyjs ran it (GLB-071); Number then refused
            // `h(#|x|)` with `h` wanting a String and `x = "zeta"`, a program
            // zyjs runs (decided 2026-10-07, with GLB-098's open half). The
            // operand is inferred like any other, or an undefined name inside
            // the bars was never reported.
            Expr::NumericEval(ne) => {
                // A character is a number, its code (D-25): only that much is
                // known before the program runs.
                match self.infer_expr(&ne.expr) {
                    ZymbolType::Char | ZymbolType::Int => ZymbolType::Int,
                    _ => ZymbolType::Any,
                }
            }
            // `x#?` answers a tuple, and the OPERAND is inferred like any other
            // expression — which is how an undefined name in it gets reported.
            //
            // The operand used to be ignored (`TypeMetadata(_)`), so
            // `user_choice#?` on a name that does not exist answered
            // `(##_, 0, ())` and `zymbol check` said "No errors or warnings",
            // while the LSP — running the analyser directly — flagged it. Three
            // ways to ask, two answers, and the quiet one was the CLI.
            //
            // A variable is defined before use or it is not; asking its type is
            // not an exception to that.
            Expr::TypeMetadata(op) => {
                let _ = self.infer_expr(&op.expr);
                ZymbolType::Tuple(vec![ZymbolType::String, ZymbolType::Int, ZymbolType::Any])
            }
            Expr::Format(op) => {
                if let Some(PrecisionOp::Round(p) | PrecisionOp::Truncate(p)) = &op.precision {
                    self.infer_precision(p);
                }
                self.infer_expr(&op.expr);
                ZymbolType::String
            }
            // Three doors (D-25): a base gives its text, the bare bars `|…|`
            // the character. The operand is inferred like any other, or a name
            // inside the bars was never checked.
            Expr::BaseConversion(op) => {
                let _ = self.infer_expr(&op.expr);
                if op.prefix == zymbol_ast::BasePrefix::Char {
                    ZymbolType::Char
                } else {
                    ZymbolType::String
                }
            }
            Expr::Round(op) => {
                self.infer_precision(&op.precision);
                self.infer_expr(&op.expr);
                ZymbolType::Float
            }
            Expr::Trunc(op) => {
                self.infer_precision(&op.precision);
                self.infer_expr(&op.expr);
                ZymbolType::Float
            }

            // Error handling
            Expr::ErrorCheck(op) => {
                self.infer_expr(&op.expr);
                ZymbolType::Bool
            }
            // `##Kind("message")`: the message is text. Refused here when its
            // type is known and is not a String; left to run time otherwise.
            Expr::ErrorConstruct(e) => {
                let t = self.infer_expr(&e.message);
                if matches!(t, ZymbolType::Int | ZymbolType::Float | ZymbolType::Number
                    | ZymbolType::Char | ZymbolType::Bool | ZymbolType::Unit
                    | ZymbolType::Array(_) | ZymbolType::Tuple(_) | ZymbolType::NamedTuple(_)
                    | ZymbolType::Function(..) | ZymbolType::Error)
                {
                    self.errors.push(
                        Diagnostic::error(format!(
                            "an error's message is a String, got {}", t.name()))
                        .with_span(e.message.span())
                        .with_help(format!(
                            "build the text first: ##{}(\"…\"), or ##{}(\"\" x) to turn a value into it",
                            e.kind, e.kind)),
                    );
                }
                ZymbolType::Error
            }
            Expr::ErrorPropagate(op) => self.infer_expr(&op.expr),

            // Execution
            Expr::Execute(_) => ZymbolType::String,
            // Every argument of `<\ … \>` is an expression (GLB-004), so it is
            // inferred like one: an undefined name, a wrong-arity call or a
            // `<~` mark inside it is refused here, as it is anywhere else
            // (GLB-075 — this arm used to answer `String` without looking).
            Expr::BashExec(be) => {
                for arg in &be.args {
                    self.infer_expr(arg);
                }
                ZymbolType::String
            }

            // Match expression
            Expr::Match(match_expr) => {
                let scrutinee_type = self.infer_expr(&match_expr.scrutinee);

                // Collect types from all case values
                let mut case_types: Vec<ZymbolType> = Vec::new();

                for case in &match_expr.cases {
                    // Validate pattern type against scrutinee
                    self.check_pattern_type(&case.pattern, &scrutinee_type);

                    // `##Kind(m) =>`: `m` is the message, a String, in this arm only.
                    let bound = case.pattern.bound_name();
                    if let Some(name) = bound {
                        self.env.enter_scope();
                        self.env.define_var(name, ZymbolType::String);
                    }

                    // Infer value type
                    if let Some(value) = &case.value {
                        case_types.push(self.infer_expr(value));
                    }

                    // Check block for return statements
                    if let Some(block) = &case.block {
                        self.env.enter_scope();
                        for stmt in &block.statements {
                            self.check_statement(stmt);
                        }
                        // A `<~` in the block leaves the function, so the arm
                        // gives the match no value of its own.
                        self.env.exit_scope();
                    }
                    if bound.is_some() {
                        self.env.exit_scope();
                    }
                }

                // Unify all case types
                if case_types.is_empty() {
                    ZymbolType::Unit
                } else {
                    self.unify_types(&case_types)
                }
            }
            Expr::Pipe(pipe) => {
                // Type of the left side (value being piped)
                let left_type = self.infer_expr(&pipe.left);

                // Type check the callable
                let callable_type = self.infer_expr(&pipe.callable);

                // Every argument is read whatever the callable is: a name nobody
                // defined was let through under `x |> f(_, nope)` (GLB-191).
                let argument_types: Vec<Option<ZymbolType>> = pipe.arguments.iter()
                    .map(|a| match a {
                        zymbol_ast::PipeArg::Placeholder => None,
                        zymbol_ast::PipeArg::Expr(e) => Some(self.infer_expr(e)),
                    })
                    .collect();

                // Determine return type based on callable
                match &callable_type {
                    ZymbolType::Function(params, ret) => {
                        // Count placeholders in arguments
                        let placeholder_count = pipe.arguments.iter()
                            .filter(|a| matches!(a, zymbol_ast::PipeArg::Placeholder))
                            .count();

                        // Validate placeholder count
                        if placeholder_count == 0 {
                            self.warnings.push(
                                Diagnostic::warning("pipe expression has no placeholder '_'")
                                    .with_span(pipe.span)
                                    .with_help("use '_' to indicate where the piped value should go")
                            );
                        } else if placeholder_count > 1 {
                            self.warnings.push(
                                Diagnostic::warning(format!(
                                    "pipe expression has {} placeholders, only first will be used",
                                    placeholder_count
                                ))
                                .with_span(pipe.span)
                            );
                        }

                        // Validate argument types
                        for (arg_index, arg) in pipe.arguments.iter().enumerate() {
                            match arg {
                                zymbol_ast::PipeArg::Placeholder => {
                                    // Placeholder gets the left type
                                    if let Some(param_type) = params.get(arg_index) {
                                        if !self.types_compatible(&left_type, param_type) {
                                            self.errors.push(
                                                Diagnostic::error(format!(
                                                    "piped value type {} incompatible with function parameter {}",
                                                    left_type.name(), param_type.name()
                                                ))
                                                .with_span(pipe.left.span())
                                            );
                                        }
                                    }
                                }
                                zymbol_ast::PipeArg::Expr(e) => {
                                    let arg_type = argument_types[arg_index].clone().unwrap_or(ZymbolType::Any);
                                    if let Some(param_type) = params.get(arg_index) {
                                        if !self.types_compatible(&arg_type, param_type) {
                                            self.errors.push(
                                                Diagnostic::error(format!(
                                                    "argument type {} incompatible with function parameter {}",
                                                    arg_type.name(), param_type.name()
                                                ))
                                                .with_span(e.span())
                                            );
                                        }
                                    }
                                }
                            }
                        }

                        *ret.clone()
                    }
                    ZymbolType::Any | ZymbolType::Unknown => {
                        // Can't infer, return Any
                        ZymbolType::Any
                    }
                    _ => {
                        self.errors.push(
                            Diagnostic::error(format!(
                                "pipe callable must be a function, got {}",
                                callable_type.name()
                            ))
                            .with_span(pipe.callable.span())
                        );
                        ZymbolType::Any
                    }
                }
            }
            Expr::DeepIndex(di) => {
                self.infer_expr(&di.array);
                self.infer_path(&di.path);
                ZymbolType::Any
            }
            Expr::FlatExtract(fe) => {
                self.infer_expr(&fe.array);
                for path in &fe.paths {
                    self.infer_path(path);
                }
                ZymbolType::Array(Box::new(ZymbolType::Any))
            }
            Expr::StructuredExtract(se) => {
                self.infer_expr(&se.array);
                for path in se.groups.iter().flat_map(|g| &g.paths) {
                    self.infer_path(path);
                }
                ZymbolType::Array(Box::new(ZymbolType::Array(Box::new(ZymbolType::Any))))
            }

            Expr::TerminalSize(_) => ZymbolType::Tuple(vec![ZymbolType::Int, ZymbolType::Int]),
        }
    }

    /// Get all collected diagnostics (errors + warnings)
    pub fn diagnostics(&self) -> Vec<Diagnostic> {
        let mut all = self.errors.clone();
        all.extend(self.warnings.clone());
        all
    }
}

impl Default for TypeChecker {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── The destructuring pattern's shape (REFERENCE.md L32) ────────────────

    /// Warnings raised by the type checker for one source.
    fn warnings_for(src: &str) -> Vec<String> {
        use zymbol_lexer::Lexer;
        use zymbol_parser::Parser;
        use zymbol_span::FileId;
        let (tokens, diags) = Lexer::new(src, FileId(0)).tokenize();
        assert!(diags.is_empty(), "lex errors: {diags:?}");
        let program = Parser::new(tokens).parse().expect("test source must parse");
        let mut checker = TypeChecker::new();
        checker.check(&program).iter().map(|d| d.message.clone()).collect()
    }

    fn shape_warnings(src: &str) -> Vec<String> {
        warnings_for(src).into_iter().filter(|m| m.contains("pattern requires")).collect()
    }

    #[test]
    fn array_pattern_on_a_tuple_literal_warns() {
        let w = shape_warnings("[x, y] = (1, 2)\n>> x ¶\n>> y ¶\n");
        assert_eq!(w, vec!["array '[ … ]' pattern requires an array, got ##)"]);
    }

    #[test]
    fn tuple_pattern_on_an_array_literal_warns() {
        let w = shape_warnings("(x, y) = [1, 2]\n>> x ¶\n>> y ¶\n");
        assert_eq!(w, vec!["tuple '( … )' pattern requires a tuple, got ##]"]);
    }

    /// The shape travels with the variable: this is the form the applications
    /// were written in, one statement apart rather than in the same one.
    #[test]
    fn array_pattern_on_a_variable_holding_a_tuple_warns() {
        let w = shape_warnings("t = (1, 2)\n[x, y] = t\n>> x ¶\n>> y ¶\n");
        assert_eq!(w.len(), 1, "expected one warning, got {w:?}");
    }

    /// And through a function's return, which is where the 24 sites fixed in
    /// klingon_galaxy on 2026-09-09 came from.
    #[test]
    fn array_pattern_on_a_tuple_returning_call_warns() {
        let w = shape_warnings("f() { <~ (1, 2) }\n[x, y] = f()\n>> x ¶\n>> y ¶\n");
        assert_eq!(w.len(), 1, "expected one warning, got {w:?}");
    }

    #[test]
    fn matching_shapes_are_silent() {
        assert!(shape_warnings("[x, y] = [1, 2]\n>> x ¶\n>> y ¶\n").is_empty());
        assert!(shape_warnings("(x, y) = (1, 2)\n>> x ¶\n>> y ¶\n").is_empty());
    }

    /// A shape this pass cannot decide says nothing. Warning on `Unknown` would
    /// refuse working programs, and there are more of those than of mistakes.
    #[test]
    fn an_undecidable_shape_is_silent() {
        assert!(shape_warnings("g(t) {\n    [x, y] = t\n    <~ x + y\n}\n>> g((1,2)) ¶\n").is_empty());
    }

    #[test]
    fn test_type_names() {
        assert_eq!(ZymbolType::Int.name(), "Int");
        assert_eq!(ZymbolType::Array(Box::new(ZymbolType::Int)).name(), "[Int]");
        assert_eq!(ZymbolType::Tuple(vec![ZymbolType::Int, ZymbolType::String]).name(), "(Int, String)");
    }

    #[test]
    fn test_is_numeric() {
        assert!(ZymbolType::Int.is_numeric());
        assert!(ZymbolType::Float.is_numeric());
        assert!(!ZymbolType::String.is_numeric());
        assert!(!ZymbolType::Bool.is_numeric());
    }

    #[test]
    fn test_type_compatibility() {
        assert!(ZymbolType::Int.is_compatible_with(&ZymbolType::Int));
        assert!(ZymbolType::Int.is_compatible_with(&ZymbolType::Float));
        assert!(ZymbolType::Any.is_compatible_with(&ZymbolType::String));
        assert!(!ZymbolType::Int.is_compatible_with(&ZymbolType::String));
    }

    #[test]
    fn test_type_env() {
        let mut env = TypeEnv::new();
        env.define_var("x", ZymbolType::Int);
        assert_eq!(env.lookup_var("x"), Some(&ZymbolType::Int));
        assert_eq!(env.lookup_var("y"), None);

        env.enter_scope();
        env.define_var("y", ZymbolType::String);
        assert_eq!(env.lookup_var("y"), Some(&ZymbolType::String));
        assert_eq!(env.lookup_var("x"), Some(&ZymbolType::Int)); // Still visible

        env.exit_scope();
        assert_eq!(env.lookup_var("y"), None); // Out of scope
    }

    #[test]
    fn test_constant_detection() {
        let mut env = TypeEnv::new();
        env.define_const("PI", ZymbolType::Float);
        assert!(env.is_constant("PI"));
        assert!(!env.is_constant("x"));
    }

    #[test]
    fn test_type_checker_errors_and_warnings_separated() {
        let checker = TypeChecker::new();
        assert!(!checker.has_errors());
        assert!(checker.get_errors().is_empty());
        assert!(checker.get_warnings().is_empty());
    }

    #[test]
    fn test_function_signature() {
        let mut env = TypeEnv::new();
        env.define_function("add", vec![ZymbolType::Int, ZymbolType::Int], ZymbolType::Int);

        let sig = env.lookup_function("add");
        assert!(sig.is_some());
        let (params, ret) = sig.unwrap();
        assert_eq!(params.len(), 2);
        assert_eq!(*ret, ZymbolType::Int);
    }

    // ── Decision 18: `#[…]` that turns out homogeneous (Depurando_GO DG-07) ──

    fn mix_unneeded(src: &str) -> Vec<String> {
        warnings_for(src).into_iter().filter(|m| m.contains("has no mixed types")).collect()
    }

    #[test]
    fn declared_mix_of_known_equal_types_warns() {
        let w = mix_unneeded("h = #[1, 2]\n>> h ¶\n");
        assert_eq!(w, vec!["this `#[…]` has no mixed types: every element is Int"]);
    }

    /// An element the analyser cannot type is compatible with everything, so it
    /// never proves a mix — and it never proves the absence of one either.
    /// `#[id(1), "x"]` is a real mix at run time; this warned "every element is
    /// Any" over it.
    #[test]
    fn declared_mix_with_an_untyped_element_does_not_warn() {
        let src = "id(p) { <~ p }\n";
        assert!(mix_unneeded(&format!("{src}c = #[id(1), \"x\"]\n>> c ¶\n")).is_empty());
        assert!(mix_unneeded(&format!("{src}c = #[id(1), id(\"x\")]\n>> c ¶\n")).is_empty());
        assert!(mix_unneeded(&format!("{src}c = #[1, id(2)]\n>> c ¶\n")).is_empty());
    }
}

/// The pattern's own spelling, what it accepts, and the type symbol of what it
/// got — or `None` when the shapes agree or the value's shape is not known.
///
/// Only a value whose shape is CERTAIN is reported. `Unknown`, `Any`, and every
/// scalar are silent: a scalar reaching a destructuring is a different mistake
/// and has its own message at run time, and guessing at `Unknown` would refuse
/// working programs.
fn destructure_shape_mismatch(
    pattern: &DestructurePattern,
    ty: &ZymbolType,
) -> Option<((&'static str, &'static str), &'static str)> {
    use zymbol_common::typesym;
    let got = match ty {
        ZymbolType::Array(_) => typesym::ARRAY,
        ZymbolType::Tuple(_) => typesym::TUPLE,
        ZymbolType::NamedTuple(_) => typesym::DICT,
        _ => return None,
    };
    let ok = match pattern {
        DestructurePattern::Array(_) => got == typesym::ARRAY,
        DestructurePattern::Positional(_) => got == typesym::TUPLE,
        DestructurePattern::NamedTuple(_) => got == typesym::DICT,
    };
    if ok {
        return None;
    }
    let want = match pattern {
        DestructurePattern::Array(_) => ("array '[ … ]'", "an array"),
        DestructurePattern::Positional(_) => ("tuple '( … )'", "a tuple"),
        DestructurePattern::NamedTuple(_) => ("dictionary '#( … )'", "a dictionary"),
    };
    Some((want, got))
}

/// The pattern that does unpack a value of this type.
fn shape_pattern_for(got: &str) -> &'static str {
    use zymbol_common::typesym;
    match got {
        s if s == typesym::ARRAY => "[ … ]",
        s if s == typesym::TUPLE => "( … )",
        _ => "#( … )",
    }
}

/// An array whose element type is not yet known learns it from what is put in.
///
/// Only from unknown to known, and never the reverse: an array that already
/// holds a type keeps it, so a second append of a different type is left to
/// `check_element_fits` — which is the check that owns heterogeneity (L11), and
/// it must not be quietly re-typed out from under it.
///
/// `Array(Any)` — what an empty `[]` literal infers as — is deliberately NOT
/// refined, even though `a = []` before the loop that fills it is the common
/// shape. Refining it makes the very next line, `a = a $+ (1, 2)`, report
/// *type mismatch: 'a' was [Any] but assigned [(Int, Int)]*: the reassignment
/// check reads a specialization as a change of type. Teaching that check to
/// accept `Array(Any) → Array(T)` is the way in, and it belongs to that check
/// rather than to this one.
fn refine_element(collection: ZymbolType, element: ZymbolType) -> ZymbolType {
    match &collection {
        ZymbolType::Array(inner)
            if matches!(**inner, ZymbolType::Unknown)
                && !matches!(element, ZymbolType::Unknown | ZymbolType::Any) =>
        {
            ZymbolType::Array(Box::new(element))
        }
        _ => collection,
    }
}
