//! Variable and constant AST nodes for Zymbol-Lang
//!
//! Contains AST structures for:
//! - Assignment: name = expr
//! - Constant declaration: name := expr (immutable)
//! - Lifetime end: \variable (explicit destruction)

use zymbol_common::BinaryOp;
use zymbol_span::Span;
use crate::Expr;

/// Surface syntax the parser desugared into a plain assignment.
///
/// `value` always holds the desugared expression (e.g. `x + 1` for `x += 1`),
/// so the interpreter, compiler and analyses never need to look at this field.
/// The formatter uses it to reprint exactly what the user wrote.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AssignSugar {
    /// Plain `name = expr`
    #[default]
    None,
    /// Compound assignment `name op= expr` (e.g. `+=`, `*=`)
    Compound(BinaryOp),
    /// `name++`
    Increment,
    /// `name--`
    Decrement,
    // `name[i] = expr` and `name[i] op= expr` had their own markers here. The
    // forms were withdrawn (decision 6) and the parser refuses them, so nothing
    // built the markers any more; they went with their readers (GLB-037). A
    // part of a collection is changed with `$~`, which is `InPlaceEdit` below.
    /// A bare `$` edit statement: `arr$+ 3`, `arr[2]$~ 99`, `arr$-[1]`, `d["k"]$~ v`.
    ///
    /// The parser desugars these into `name = <the same $ expression>`, which is
    /// observably identical because Zymbol assigns collections by value and has
    /// no aliasing (`DI-04`) — nobody else holds the old one. What the marker
    /// carries is the *source form*, and two things need it: the formatter, to
    /// reprint what was written, and the tuple guard, because `t$+ 3` and
    /// `t[1]$~ 99` written as statements mean "modify this tuple" and a tuple
    /// does not change, while `u = t$+ 3` derives a second one and is fine.
    ///
    /// This is decision 12 of `Divergente_ES/forma/README.md`, the rule of the
    /// result: a `$` whose result is *used* builds, a `$` that *is* the whole
    /// statement modifies in place. Before it, a bare `$+` statement did nothing
    /// at all, without a warning (`DI-01`), and `arr[i]$~ v` as a statement did
    /// not even parse.
    InPlaceEdit,
}

/// Where a hot definition lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotAnchor {
    /// `x°` — at the nearest enclosing `@`: it ends with the loop.
    Loop,
    /// `°x` — above the nearest `@`: it outlives the loop.
    Above,
}

impl HotAnchor {
    /// The anchor of a name written with these marks.
    pub fn of(hot: bool, pre_hot: bool) -> Option<Self> {
        if pre_hot {
            Some(HotAnchor::Above)
        } else if hot {
            Some(HotAnchor::Loop)
        } else {
            None
        }
    }
}

/// What a hot name holds before its first use: the neutral of the operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotNeutral {
    /// `0`, for a sum and for anything with no neutral of its own
    Zero,
    /// `1`, for `*`, `/` and `/!`
    One,
    /// `[]`, for `$+`
    EmptyArray,
    /// `""`, for juxtaposition and `$++`
    EmptyText,
}

/// Assignment statement: name = expr
#[derive(Debug, Clone)]
pub struct Assignment {
    pub name: String,
    pub value: Expr,
    pub span: Span,
    /// `x° op= n` — anchor to nearest enclosing `@` scope
    pub hot: bool,
    /// `°x op= n` — anchor to the scope above the nearest enclosing `@`
    pub pre_hot: bool,
    /// Where this assignment brings its name into being on its first use, or
    /// `None` for a plain one. The mark on the left decides; without one, the
    /// mark on the name's own occurrence in the value: `total = °total + n` and
    /// `°total += n` are one statement written twice (GUIDE § 4). `hot` and
    /// `pre_hot` keep what was WRITTEN, for the formatter; an engine and the
    /// checker ask this.
    pub anchor: Option<HotAnchor>,
    /// Surface form this assignment was written in (`+=`, `++`, …)
    pub sugar: AssignSugar,
    /// The edit exactly as it was WRITTEN, when `value` is a rewritten form.
    ///
    /// A statement-level edit whose receiver lives inside the name — `d.x$+ 3`,
    /// `d.x["y"]$~ 5` — is executed as a deep write at that path, because that
    /// is the only shape that can be assigned back to `d` without replacing it.
    /// That is not what the author wrote, and FORMATTER_RULES §2.1 says the
    /// surface reprints as written; §12 names this remedy — record the form the
    /// AST would otherwise lose. `None` everywhere else, which is every
    /// assignment that was not rewritten.
    pub written: Option<Box<Expr>>,
}

/// Constant declaration: name := expr (immutable)
#[derive(Debug, Clone)]
pub struct ConstDecl {
    pub name: String,
    pub value: Expr,
    pub span: Span,
}

/// Lifetime end: \variable (explicit variable destruction)
#[derive(Debug, Clone)]
pub struct LifetimeEnd {
    pub variable_name: String,
    pub span: Span,
}

impl Assignment {
    pub fn new(name: String, value: Expr, span: Span) -> Self {
        Self { name, value, span, hot: false, pre_hot: false, anchor: None, sugar: AssignSugar::None, written: None }
    }

    pub fn new_hot(name: String, value: Expr, span: Span) -> Self {
        Self { name, value, span, hot: true, pre_hot: false, anchor: Some(HotAnchor::Loop), sugar: AssignSugar::None, written: None }
    }

    pub fn new_pre_hot(name: String, value: Expr, span: Span) -> Self {
        Self { name, value, span, hot: false, pre_hot: true, anchor: Some(HotAnchor::Above), sugar: AssignSugar::None, written: None }
    }

    /// The neutral of the operation this assignment makes on its own name.
    ///
    /// One function for the two engines: each had its own, and they disagreed
    /// about `$++` and about a value in parentheses (GLB-189).
    pub fn neutral(&self) -> HotNeutral {
        let own = |e: &Expr| matches!(e.unwrap_group(), Expr::Identifier(id) if id.name == self.name);
        match self.value.unwrap_group() {
            Expr::CollectionAppend(op) => {
                // `x$+ a$+ b` appends to `x` twice.
                let mut receiver = op.collection.unwrap_group();
                while let Expr::CollectionAppend(inner) = receiver {
                    receiver = inner.collection.unwrap_group();
                }
                if own(receiver) { HotNeutral::EmptyArray } else { HotNeutral::Zero }
            }
            Expr::ConcatBuild(op) if own(&op.base) => HotNeutral::EmptyText,
            Expr::Binary(bin) => match bin.op {
                BinaryOp::Concat => HotNeutral::EmptyText,
                BinaryOp::Mul | BinaryOp::Div | BinaryOp::IntDiv if own(&bin.left) => HotNeutral::One,
                _ => HotNeutral::Zero,
            },
            _ => HotNeutral::Zero,
        }
    }
}

impl ConstDecl {
    pub fn new(name: String, value: Expr, span: Span) -> Self {
        Self { name, value, span }
    }
}

impl LifetimeEnd {
    pub fn new(variable_name: String, span: Span) -> Self {
        Self { variable_name, span }
    }
}

// ── Destructuring assignment ─────────────────────────────────────────────────

/// A single item in an array or positional-tuple destructure pattern
#[derive(Debug, Clone)]
pub enum DestructureItem {
    /// `name` — bind element to variable
    Bind(String),
    /// `*name` — collect remaining elements into a new array
    Rest(String),
    /// `_` — discard element
    Ignore,
}

/// The overall pattern on the left-hand side of a destructure assignment
#[derive(Debug, Clone)]
pub enum DestructurePattern {
    /// `[a, b, *rest]` — array destructuring
    Array(Vec<DestructureItem>),
    /// `(a, b, c)` — positional tuple destructuring
    Positional(Vec<DestructureItem>),
    /// `(field: var, ...)` — named tuple destructuring
    NamedTuple(Vec<(String, String)>),
}

impl DestructurePattern {
    /// The names this pattern binds, in order — what a loop head has to declare
    /// so `@ (k, v):pares` is not "undefined variable 'k'".
    pub fn bound_names(&self) -> Vec<String> {
        match self {
            DestructurePattern::Array(items) | DestructurePattern::Positional(items) => items
                .iter()
                .filter_map(|i| match i {
                    DestructureItem::Bind(n) | DestructureItem::Rest(n) => Some(n.clone()),
                    DestructureItem::Ignore => None,
                })
                .collect(),
            DestructurePattern::NamedTuple(pairs) => {
                pairs.iter().map(|(_, v)| v.clone()).collect()
            }
        }
    }
}

/// Destructure assignment: `[a, b] = expr` / `(name: n, age: a) = expr`
#[derive(Debug, Clone)]
pub struct DestructureAssign {
    pub pattern: DestructurePattern,
    pub value: Box<Expr>,
    pub span: Span,
}

impl DestructureAssign {
    pub fn new(pattern: DestructurePattern, value: Expr, span: Span) -> Self {
        Self { pattern, value: Box::new(value), span }
    }
}

/// The names a loop's body gives birth to with `°`, by where they live.
///
/// A loop body runs again: a name marked at its end is there when the next pass
/// starts, so whoever keeps the names — the checker, the VM's compiler — has to
/// know them before reading the first statement. Blocks inside the body belong
/// to it (`?`, `!?`, `??`, `>>|`); a lambda and a function are frames of their
/// own and are not looked into.
#[derive(Debug, Default)]
pub struct HotNames {
    /// In this loop's own scope: its `x°`, and the `°x` of a loop written
    /// directly inside it. They are new each time the loop starts.
    pub here: Vec<(String, Span)>,
    /// Above this loop: its `°x`. Each name with the first assignment that marks it.
    pub above: Vec<(String, Span)>,
}

impl HotNames {
    /// The hot names of a loop with this body.
    pub fn of_loop(body: &crate::Block) -> Self {
        let mut names = HotNames::default();
        names.read(&body.statements);
        names
    }

    fn read(&mut self, statements: &[crate::Statement]) {
        use crate::Statement;
        let add = |list: &mut Vec<(String, Span)>, name: &str, at: Span| {
            if !list.iter().any(|(n, _)| n == name) {
                list.push((name.to_string(), at));
            }
        };
        for stmt in statements {
            match stmt {
                Statement::Assignment(a) => match a.anchor {
                    Some(HotAnchor::Loop) => add(&mut self.here, &a.name, a.span),
                    Some(HotAnchor::Above) => add(&mut self.above, &a.name, a.span),
                    None => {}
                },
                Statement::Loop(inner) => {
                    for (name, at) in HotNames::of_loop(&inner.body).above {
                        add(&mut self.here, &name, at);
                    }
                }
                Statement::If(i) => {
                    self.read(&i.then_block.statements);
                    for branch in &i.else_if_branches {
                        self.read(&branch.block.statements);
                    }
                    if let Some(block) = &i.else_block {
                        self.read(&block.statements);
                    }
                }
                Statement::Try(t) => {
                    self.read(&t.try_block.statements);
                    for clause in &t.catch_clauses {
                        self.read(&clause.block.statements);
                    }
                    if let Some(finally) = &t.finally_clause {
                        self.read(&finally.block.statements);
                    }
                }
                Statement::Match(m) => {
                    for case in &m.cases {
                        if let Some(block) = &case.block {
                            self.read(&block.statements);
                        }
                    }
                }
                Statement::TuiBlock(t) => self.read(&t.body.statements),
                _ => {}
            }
        }
    }
}
