//! Parser for Zymbol-Lang
//!
//! Phase 0: Only parses >> "string" statements
//! Phase 1: Parses assignments and identifiers

use zymbol_ast::{
    Assignment, AssignSugar,
    BasePrefix, Block, CastKind, Expr, ExprStatement, FormatKind,
    FunctionCallExpr, IdentifierExpr, IndexExpr, LiteralExpr,
    NumericCastExpr, Program, RangeExpr, Statement, TypeMetadataExpr,
};
use zymbol_ast::{CollectionUpdateExpr, DeepIndexExpr, NavPath, NavStep};
use zymbol_common::Literal;
use zymbol_error::Diagnostic;
use zymbol_lexer::{StringPart, Token, TokenKind};
use zymbol_span::Span;

mod literals;
mod io;
mod if_stmt;
mod loops;
mod match_stmt;
mod variables;
mod functions;
mod collections;
mod collection_ops;
mod string_ops;
mod expressions;
mod data_ops;
mod script_exec;
mod modules;
mod error_handling;
mod index_nav;

/// Parser for Zymbol source code
pub struct Parser {
    tokens: Vec<Token>,
    current: usize,
    diagnostics: Vec<Diagnostic>,
    /// How many `…|expr|` forms enclose the expression being parsed. Inside
    /// one, a `|` closes it; outside, a `|` opens the bare bars `|expr|` (D-25)
    /// and can follow a value on the same line: `s = "a" |n|`.
    bar_depth: u32,
    /// The names written with `°` so far, in the environment being read: what
    /// `Assignment::anchor` is decided from. A lambda's body and a block have
    /// their own, which end with them.
    marked: Vec<(String, zymbol_ast::HotAnchor)>,
}

impl Parser {
    pub fn new(tokens: Vec<Token>) -> Self {
        Self {
            tokens,
            current: 0,
            diagnostics: Vec::new(),
            bar_depth: 0,
            marked: Vec::new(),
        }
    }

    /// Parse the token stream into an AST
    pub fn parse(mut self) -> Result<Program, Vec<Diagnostic>> {
        let mut module_decl = None;
        let mut imports = Vec::new();
        let mut statements = Vec::new();

        if matches!(self.peek().kind, TokenKind::Hash) {
            // Module file: parse the closed block # name { ... }
            match self.parse_module_block() {
                Ok((decl, mod_imports, mod_stmts)) => {
                    module_decl = Some(decl);
                    imports = mod_imports;
                    statements = mod_stmts;
                }
                Err(diag) => {
                    self.diagnostics.push(diag);
                }
            }
            // Nothing is allowed after the closing }
            if !self.is_at_end() && self.diagnostics.is_empty() {
                let span = self.peek().span;
                self.diagnostics.push(
                    Diagnostic::error("unexpected token after module block")
                        .with_span(span)
                        .with_help("a module file must contain only: # name { ... }"),
                );
            }
        } else {
            // Executable program: imports first, then statements
            while matches!(self.peek().kind, TokenKind::ModuleImport) {
                let stmt_start = self.current;
                match self.parse_import_statement() {
                    Ok(import) => imports.push(import),
                    Err(diag) => {
                        self.diagnostics.push(diag);
                        // One token was not enough: `<# ./2bad => m` reported
                        // `expected module path` and then `unexpected token:
                        // FatArrow` about the `=>` the first error had already
                        // decided was unreachable. The other two recovery loops
                        // have skipped the whole statement since GLB-007; this
                        // one was left behind (GLB-028).
                        self.skip_statement(stmt_start, false);
                    }
                }
            }

            while !self.is_at_end() {
                let stmt_start = self.current;
                match self.parse_statement() {
                    Ok(stmt) => {
                        statements.push(stmt);
                        if matches!(self.peek().kind, TokenKind::Semicolon) {
                            self.advance();
                        }
                    }
                    Err(diag) => {
                        self.diagnostics.push(diag);
                        // Past the whole statement — see `skip_statement`.
                        // The start is what tells it how many braces the
                        // refusal left open behind the cursor.
                        self.skip_statement(stmt_start, false);
                    }
                }
            }
        }

        if self.diagnostics.is_empty() {
            Ok(Program::new_with_module(module_decl, imports, statements))
        } else {
            // A parser diagnostic that points AT a token the lexer already
            // refused is a second error about the first one's leftovers — and
            // it prints the lexer's payload in Rust's Debug spelling to a
            // reader who never asked: `expected expression, found
            // Error("invalid float: '1.0e+'")`. The lexer has said what is
            // wrong with that token and the parser has nothing to add
            // (GLB-028).
            //
            // Only `check` and the LSP reach here with such a token at all:
            // `run` and `build` stop on the lexer's diagnostics and never
            // parse. Which is why this cascade was three times the size on the
            // surface an editor uses — 31 programs against 10.
            //
            // The list can end up empty, and that is the right answer: the file
            // is still refused, and the one message it deserves has already
            // been emitted by the lexer.
            let refused: Vec<zymbol_span::Span> = self
                .tokens
                .iter()
                .filter(|t| matches!(t.kind, TokenKind::Error(_)))
                .map(|t| t.span)
                .collect();
            if !refused.is_empty() {
                self.diagnostics
                    .retain(|d| !d.span.is_some_and(|s| refused.contains(&s)));
            }

            Err(self.diagnostics)
        }
    }

    /// Consume the rest of the current statement, so a refusal does not become a
    /// cascade.
    ///
    /// The recovery in `parse_block` advances by ONE token after a failed
    /// statement, which is enough to make progress and not enough to get past
    /// the statement that failed. So `a[2] = 99` reported the real refusal —
    /// "indexed assignment does not exist" — and then `unexpected token:
    /// Integer(99)`, a second error about the leftovers of the first, with a
    /// `help:` listing every statement keyword. A reader cannot act on that, and
    /// it buries the message that matters.
    ///
    /// Called by a refusal that has already decided the whole statement is
    /// wrong: there is nothing further to learn from parsing its tail.
    /// `stmt_start` is where the failed statement BEGAN.
    ///
    /// A refusal raised inside a body — a match arm, a catch header, an
    /// `_?` — leaves braces open behind the cursor, and a skip that starts
    /// counting from zero stops on the `}` that closes them instead of
    /// swallowing it. The next round then reads a lone brace as a statement:
    /// `unexpected token: RBrace`, a second error about the first one's
    /// leftovers (GLB-028). Counting from the statement's first token is what
    /// tells the skip how deep it already is.
    /// `inside_block` says whether a `parse_block` is running above this skip.
    /// If one is, it stops on the `}` that closes it and the skip must leave it
    /// alone; at the top level nothing is waiting for a stray `}`, so it has to
    /// be consumed or recovery never moves past it.
    pub(crate) fn skip_statement(&mut self, stmt_start: usize, inside_block: bool) {
        // Always advance at least once: the caller is recovering from a failed
        // statement, and a skip that can consume nothing turns recovery into a
        // loop. `}` and `;` end a statement, so stopping ON them is right —
        // stopping on them without having moved is not.
        if self.is_at_end() { return; }
        // A statement that has a BODY is not over at its head, and the body's
        // braces have to be counted or the skip stops inside it (GLB-007).
        // `? m[1][1] == 1 { >> "si" ¶ }` fails in the CONDITION, so no
        // `parse_block` is running to own the `{ … }`; the old skip walked to
        // the `}`, stopped there, and the next round read a lone brace as a
        // statement. Which is this function's whole purpose.
        //
        // `depth` is what tells the two braces apart: one this statement opened
        // (skip it, body and all) from one that closes the block we are inside
        // (leave it — it belongs to `parse_block`, which stops on it). It starts
        // at whatever the failed statement left open, not at zero: that is the
        // half of GLB-007 that stayed broken, and it is why `?? v { 1 "uno" … }`
        // and `:! ## { … }` each reported a brace they had already opened.
        let mut depth = self.tokens[stmt_start..self.current.min(self.tokens.len())]
            .iter()
            .fold(0usize, |d, t| match t.kind {
                TokenKind::LBrace => d + 1,
                TokenKind::RBrace => d.saturating_sub(1),
                _ => d,
            });
        // A `}` at depth 0 is not this statement's: it closes the block we are
        // inside, and `parse_block` stops on it. Taking it anyway ate the brace
        // that closed a function body, so the module's own brace was read as
        // that body's and the module was reported unclosed — a second error
        // about the first one's leftovers. The mandatory advance below is what
        // keeps recovery moving, and it is only mandatory for a statement that
        // consumed nothing: one that got somewhere has already made progress.
        if inside_block
            && depth == 0
            && matches!(self.peek().kind, TokenKind::RBrace)
            && self.current > stmt_start
        {
            return;
        }
        let mut line = self.peek().span.start.line;
        // The first token is taken whatever it is, but it is still counted:
        // `_? {` refuses standing ON the brace that opens the else body, and an
        // uncounted one put the skip back outside a body it was inside.
        match self.peek().kind {
            TokenKind::LBrace => depth += 1,
            TokenKind::RBrace => depth = depth.saturating_sub(1),
            _ => {}
        }
        self.advance();
        while !self.is_at_end() {
            match self.peek().kind {
                TokenKind::LBrace => depth += 1,
                TokenKind::RBrace => {
                    if depth == 0 { break; }
                    depth -= 1;
                    // Consume the brace that closed the body, and carry the
                    // line rule on from ITS line. Falling through to the check
                    // below would compare the brace's line with the statement's
                    // and break here, leaving behind the very brace this arm
                    // exists to swallow — which is what the multi-line `?` did.
                    // Resuming from here also keeps whatever continues the
                    // statement (`?? { … }` on the same line) inside the skip.
                    line = self.peek().span.start.line;
                    self.advance();
                    continue;
                }
                TokenKind::Semicolon if depth == 0 => break,
                _ => {}
            }
            // The line rule holds outside a body and not inside one: a block
            // spans lines by definition, and stopping at its first newline
            // would leave the same lone brace behind, further down.
            if depth == 0 && self.peek().span.start.line != line {
                break;
            }
            self.advance();
        }
    }

    /// Consume a `#>` and the braced list that follows it, matching braces.
    ///
    /// Used by the refusal above: the block is one construct and refusing it is
    /// one diagnostic, so its body must not be read as statements.
    fn skip_export_block(&mut self) {
        if self.is_at_end() { return; }
        self.advance(); // the `#>`
        if !matches!(self.peek().kind, TokenKind::LBrace) { return; }
        let mut depth = 0usize;
        while !self.is_at_end() {
            match self.peek().kind {
                TokenKind::LBrace => depth += 1,
                TokenKind::RBrace => {
                    depth -= 1;
                    if depth == 0 {
                        self.advance();
                        return;
                    }
                }
                _ => {}
            }
            self.advance();
        }
    }

    /// True when the token after this one is `open` and stands on its line: on
    /// the next one it opens a statement — `a` and then `(b, c) = t` — and not
    /// the arguments or the index of what came before (GLB-193).
    fn next_opens(&self, open: TokenKind) -> bool {
        self.peek_ahead(1)
            .is_some_and(|t| t.kind == open && t.span.start.line == self.peek().span.end.line)
    }

    /// True when `name[…]` at statement position is an indexed *assignment*
    /// (`arr[i] = v`, `arr[i] += v`) rather than an edit statement
    /// (`arr[i]$~ v`) or anything else that merely starts with a bracket.
    ///
    /// Saves and restores the position, like the other `is_*` probes.
    fn is_indexed_assignment(&mut self) -> bool {
        let saved = self.current;
        self.advance(); // name
        // Every consecutive bracket group, not just the first: `m[1][2] = 77`
        // has to reach the same refusal as `m[2] = 77`, or it falls through to
        // an expression statement and the reader gets "unexpected token: Assign"
        // — a fact about the parser, not about the language.
        while matches!(self.peek().kind, TokenKind::LBracket) {
            self.advance(); // [
            let mut depth = 1;
            while depth > 0 && !self.is_at_end() {
                match self.peek().kind {
                    TokenKind::LBracket => depth += 1,
                    TokenKind::RBracket => depth -= 1,
                    _ => {}
                }
                self.advance();
            }
        }
        let answer = matches!(
            self.peek().kind,
            TokenKind::Assign
                | TokenKind::PlusAssign
                | TokenKind::MinusAssign
                | TokenKind::StarAssign
                | TokenKind::SlashAssign
                | TokenKind::SlashBangAssign
                | TokenKind::PercentAssign
                | TokenKind::CaretAssign
        );
        self.current = saved;
        answer
    }

    /// A statement that is an expression — and, when that expression is an
    /// editing `$`, the in-place edit it spells.
    ///
    /// Decision 12, the rule of the result: a `$` edit whose result is the
    /// whole statement modifies in place. It desugars to
    /// `name = <the same expression>`, which is observably the same thing
    /// because collections assign by value and there is no aliasing (DI-04) —
    /// and the sugar marker keeps the source form for the formatter and for the
    /// tuple guard. Before this, a bare `arr$+ 3` parsed, ran, and did nothing
    /// at all, with no warning (DI-01).
    ///
    /// Shared by the plain name and the hot one. The hot branch used to return
    /// a bare `Statement::Expr` here, so giving it the bracket gate without
    /// this would have bought `x°[1]$~ 5` a parse and DI-01 all over again.
    fn parse_expr_or_edit_statement(&mut self) -> Result<Statement, Diagnostic> {
        let expr = self.parse_expr()?;
        let span = expr.span();
        let mk = |root: EditRoot, value: Expr, written: Option<Box<Expr>>| {
            Ok(Statement::Assignment(Assignment {
                name: root.name,
                value,
                span,
                // The edit writes back to the name the receiver came from, so
                // it writes back with that name's anchoring: `x°[1]$~ 5` is a
                // write to the loop-local `x`, not to whatever `x` ordinary
                // scoping would find.
                hot: root.hot,
                pre_hot: root.pre_hot,
                anchor: zymbol_ast::HotAnchor::of(root.hot, root.pre_hot),
                sugar: AssignSugar::InPlaceEdit,
                written,
            }))
        };
        match classify_edit(&expr) {
            EditAnchor::Whole(root) => return mk(root, expr, None),
            EditAnchor::Path(root, steps) => {
                // The rewrite is what runs; the original is what the formatter
                // reprints (FORMATTER_RULES §2.1).
                let written = Box::new(expr.clone());
                let value = rewrite_edit_at_path(expr, &root, steps, span);
                return mk(root, value, Some(written));
            }
            // Decision 20, finally enforced: an edit with nowhere to write is
            // refused. The comment on the old `in_place_edit_target` had
            // promised this since it was written and nothing did it — the
            // statement fell through to `Statement::Expr`, ran, and threw the
            // result away in silence.
            EditAnchor::Unanchored(help) => {
                return Err(Diagnostic::error("this edit has nothing to write into")
                    .with_span(span)
                    .with_help(help));
            }
            EditAnchor::NotAnEdit => {}
        }
        Ok(Statement::Expr(ExprStatement::new(expr, span)))
    }

    /// Refuse `arr[i][j]` — chained brackets, at any depth and in any position.
    ///
    /// Nesting is navigated with `>`: `arr[i>j]`. The *write* form was withdrawn
    /// first (`m[i][j] = v` in `parse_variable`, `d["x"]["y"]$~ v` in
    /// `reject/collections/11`), on the argument that reaching inside a
    /// structure and naming a variable are two operations and must not share a
    /// notation. The read was left parsing and documented as deprecated, which
    /// gave the language two ways to spell the same access with nothing in any
    /// engine to tell them apart — a deprecation that lived only in prose.
    ///
    /// Called with the base expression *before* the next `[` is consumed, so the
    /// refusal is this diagnostic and not a cascade of leftovers — and before
    /// the group is read, so it lands whatever follows it. A chained access is
    /// refused for READING and for every action alike: `arr[1][1]`,
    /// `arr[1][1]$~ 0`, `x = arr[1][1]$~ 0` and `arr[1][1]$+ 5` are one rule,
    /// not four. Letting `$~` through so the edit could reach its own refusal
    /// left exactly two ways past it — the two forms above that have somewhere
    /// to put the result, so they never reached that refusal at all and ran.
    ///
    /// `Index` and `DeepIndex` only: those are the two element accesses, and
    /// `arr[[i>j]]` / `arr[p ; q]` build a new collection rather than reach into
    /// one.
    pub(crate) fn reject_chained_index(&mut self, base: &Expr) -> Result<(), Diagnostic> {
        // Through the parentheses too: `(m[1])[2]` is the navigator written twice
        // with a group around the first half, not the index of a result
        // (GLB-087, decided 2026-10-03). The result of an operation or a call
        // in parentheses is still indexed — `(a$^+)[1]`, `(f())[1]`.
        let base = base.unwrap_group();
        if !matches!(base, Expr::Index(_) | Expr::DeepIndex(_)) {
            return Ok(());
        }
        let span = base.span().to(&self.bracket_group_end_span());
        let name = Self::index_root_name(base);
        // GLB-007: the refusal does NOT skip the statement, though every other
        // one here used to. Both recovery loops — `parse_block`'s and the
        // top-level one — already call `skip_statement` in their `Err` arm, so
        // skipping here made it run twice, and the second run's unconditional
        // `advance()` ate the `}` closing the block. `@ i:1..2 { >> m[i][1] ¶ }`
        // then reported `expected '}' to close block` about a brace that was
        // there: the cascade `skip_statement` exists to prevent, one token
        // further along.
        Err(Diagnostic::error(format!(
            "chained index does not exist: '{}[…][…]' is not a form of Zymbol",
            name
        ))
        .with_span(span)
        .with_help(format!(
            "nesting is navigated with '>', so this is '{}[i>j]' — one bracket group addresses one element, however deep it lies",
            name
        )))
    }

    /// Span of the `]` closing the bracket group that starts at `peek()`.
    ///
    /// Looks ahead without consuming: the caller is building a diagnostic and
    /// still owns the token stream. Falls back to the `[` itself at end of
    /// input, so an unterminated group cannot panic here — it is the lexer's
    /// and the caller's error to report, not this helper's.
    fn bracket_group_end_span(&self) -> Span {
        let mut depth = 0usize;
        let mut i = 0usize;
        while let Some(tok) = self.peek_ahead(i) {
            match tok.kind {
                TokenKind::LBracket => depth += 1,
                TokenKind::RBracket => {
                    depth -= 1;
                    if depth == 0 {
                        return tok.span;
                    }
                }
                _ => {}
            }
            i += 1;
        }
        self.peek().span
    }

    /// The name the chained access hangs off, for the message and its `help`.
    ///
    /// Walks down the accesses to the identifier at the root. Anything else at
    /// the root — a literal, a call — has no name to quote, and the rule is
    /// about the notation rather than the receiver, so it is written as the
    /// notation itself.
    fn index_root_name(expr: &Expr) -> String {
        match expr.unwrap_group() {
            Expr::Identifier(id) => id.name.clone(),
            Expr::Index(ix) => Self::index_root_name(&ix.array),
            Expr::DeepIndex(dx) => Self::index_root_name(&dx.array),
            _ => "…".to_string(),
        }
    }

    /// Parse a single statement
    fn parse_statement(&mut self) -> Result<Statement, Diagnostic> {
        // Same shape as the `ModuleImport` arm below, and the same reason. An
        // export block is only ever read inside `# name { … }`, so one that
        // arrives here is at file level; the generic arm said `unexpected token:
        // ExportBlock` with `help: expected statement`, which names the token
        // and not the rule — while the browser engine ran the file
        // (`reject/modules/export_block_at_file_level_m.zy`). It is the other
        // half of L48: a module that omitted `#>` was told its *function* was
        // not exported, so a reader added the block where they could, and this
        // is where.
        //
        // Handled before the match rather than inside it because the whole block
        // has to be consumed: leaving its body behind reported a second error
        // about the closing `}`, which is the cascade `skip_statement` exists to
        // prevent, and `skip_statement` stops at the end of the LINE.
        if matches!(self.peek().kind, TokenKind::ExportBlock) {
            let span = self.peek().span;
            self.skip_export_block();
            return Err(Diagnostic::error("an export block belongs inside a module block")
                .with_span(span)
                .with_help("move this `#>` inside `# name { … }` — a module declares what it exports, and only a module can"));
        }

        let token = self.peek();

        match &token.kind {
            TokenKind::SetNumeralMode(base) => {
                let base = *base;
                let span = token.span;
                self.advance(); // consume the token
                Ok(Statement::SetNumeralMode { base, span })
            }
            TokenKind::Output => self.parse_output(),
            TokenKind::OutputClear => self.parse_clear_screen(),
            TokenKind::OutputPos => self.parse_output_pos(),
            TokenKind::OutputGate => self.parse_tui_block(),
            TokenKind::Input => self.parse_input(),
            TokenKind::KeyBlock => self.parse_key_input(true),
            TokenKind::KeyNonBlock => self.parse_key_input(false),
            TokenKind::CliArgsCapture => self.parse_cli_args_capture(),
            TokenKind::Question => self.parse_if(),
            TokenKind::DoubleQuestion => self.parse_match_statement(),
            TokenKind::At | TokenKind::AtColonLabel(_) => self.parse_loop(),
            TokenKind::AtBreak | TokenKind::AtColonLabelBreak(_) => self.parse_break(),
            TokenKind::AtContinue | TokenKind::AtColonLabelContinue(_) => self.parse_continue(),
            TokenKind::AtTilde => self.parse_sleep(),
            TokenKind::TryBlock => self.parse_try_statement(),
            TokenKind::Newline | TokenKind::Backslash2 => self.parse_newline(),
            TokenKind::Backslash => self.parse_lifetime_end(),
            TokenKind::Return => self.parse_return(),
            TokenKind::Ident(_) => {
                // Look ahead to distinguish between function declaration, function call, assignment, and const decl
                // Function declaration: name(...) { }
                // Function call (as statement): name(...) (no block after)
                // Constant declaration: name := ...
                // Assignment: name = ...

                // Check for const declaration first (:=)
                if self.peek_ahead(1).map(|t| matches!(t.kind, TokenKind::ConstAssign)).unwrap_or(false) {
                    return self.parse_const_decl();
                }

                // Check for module void call: alias::fn(...) — GAP G11
                if self.peek_ahead(1).map(|t| matches!(t.kind, TokenKind::ScopeResolution)).unwrap_or(false) {
                    return self.parse_function_call_statement();
                }

                if self.peek_ahead(1).is_some_and(|t| matches!(t.kind, TokenKind::LParen)) {
                    // It's either a function declaration or a function call statement
                    // We need to scan for the closing ) and check if there's a { after it

                    // Save current position
                    let saved_pos = self.current;

                    // Skip identifier
                    self.advance();
                    // Skip (
                    self.advance();

                    // Scan for matching )
                    let mut depth = 1;
                    while depth > 0 && !self.is_at_end() {
                        match self.peek().kind {
                            TokenKind::LParen => depth += 1,
                            TokenKind::RParen => depth -= 1,
                            _ => {}
                        }
                        self.advance();
                    }

                    // Check what's after the )
                    let has_block = matches!(self.peek().kind, TokenKind::LBrace);

                    // Restore position
                    self.current = saved_pos;

                    if has_block {
                        self.parse_function_decl()
                    } else if self.next_opens(TokenKind::LParen) {
                        // Function call as statement (discard return value)
                        self.parse_function_call_statement()
                    } else {
                        // The `(` is on the next line, and opens a statement
                        self.parse_expr_or_edit_statement()
                    }
                } else {
                    // If next token is an assignment operator, route to parse_assignment.
                    // A bare identifier (or expression starting with one) gets parsed as
                    // an expression statement — this makes REPL inspection work naturally.
                    let is_assignment_op = self.peek_ahead(1)
                        .map(|t| matches!(t.kind,
                            TokenKind::Assign
                            | TokenKind::PlusAssign
                            | TokenKind::MinusAssign
                            | TokenKind::StarAssign
                            | TokenKind::SlashAssign
                            | TokenKind::SlashBangAssign
                            | TokenKind::PercentAssign
                            | TokenKind::CaretAssign
                            | TokenKind::PlusPlus
                            | TokenKind::MinusMinus
                            | TokenKind::DollarExclaimExclaim
                        ))
                        .unwrap_or(false)
                        // `name[` used to route here unconditionally, which made
                        // the parser demand `=` after the bracket and turned
                        // `arr[2]$~ 99` into "expected '=' after index
                        // expression". Look past the bracket instead: only an
                        // actual indexed *assignment* belongs in
                        // `parse_assignment`; `arr[2]$~ 99` is an edit statement
                        // and is parsed as the expression it is (decision 12).
                        || (self.next_opens(TokenKind::LBracket) && self.is_indexed_assignment());
                    if is_assignment_op {
                        self.parse_assignment()
                    } else {
                        self.parse_expr_or_edit_statement()
                    }
                }
            }
            TokenKind::HotIdent(_) => {
                // Hot identifier: only valid for assignments (LHS hot) or expression statements
                let is_assignment_op = self.peek_ahead(1)
                    .map(|t| matches!(t.kind,
                        TokenKind::Assign
                        | TokenKind::PlusAssign
                        | TokenKind::MinusAssign
                        | TokenKind::StarAssign
                        | TokenKind::SlashAssign
                        | TokenKind::SlashBangAssign
                        | TokenKind::PercentAssign
                        | TokenKind::CaretAssign
                        | TokenKind::PlusPlus
                        | TokenKind::MinusMinus
                        | TokenKind::DollarExclaimExclaim
                    ))
                    .unwrap_or(false)
                    // `x°[` used to route here unconditionally, where the plain
                    // `x[` has asked `is_indexed_assignment` since decision 12.
                    // The asymmetry cost the hot name both halves of the form:
                    // `x°[1]$~ 5` — the edit COLLECTIONS.md declares — and the
                    // bare read `x°[1]` were refused, while the very same read
                    // in any expression position (`>> x°[1] ¶`) worked. What
                    // they were refused WITH was the last caller of the
                    // withdrawn indexed assignment's message, whose help taught
                    // `arr[i] = val` (GLB-027).
                    || (self.next_opens(TokenKind::LBracket) && self.is_indexed_assignment());
                if is_assignment_op {
                    self.parse_assignment()
                } else {
                    self.parse_expr_or_edit_statement()
                }
            }
            TokenKind::PreHotIdent(_) => {
                // Pre-hot identifier (°x): only valid as LHS of assignment
                //
                // The `[` case is included for the same reason the plain
                // identifier above includes it: `°x[1] = 5` fails for what it
                // IS — indexed assignment, which the language does not have —
                // and putting a `°` in front does not change that. Without this
                // the marker was diagnosed first, so the same mistake got one
                // sentence with `°` and another without (GLB-035, decided
                // 2026-09-23).
                let is_assignment_op = self.peek_ahead(1)
                    .map(|t| matches!(t.kind,
                        TokenKind::Assign
                        | TokenKind::PlusAssign
                        | TokenKind::MinusAssign
                        | TokenKind::StarAssign
                        | TokenKind::SlashAssign
                        | TokenKind::SlashBangAssign
                        | TokenKind::PercentAssign
                        | TokenKind::CaretAssign
                        | TokenKind::PlusPlus
                        | TokenKind::MinusMinus
                    ))
                    .unwrap_or(false)
                    || (self.next_opens(TokenKind::LBracket) && self.is_indexed_assignment());
                if is_assignment_op {
                    self.parse_assignment()
                } else {
                    let span = self.peek().span;
                    Err(Diagnostic::error("'°name' is only valid as an assignment target")
                        .with_span(span)
                        .with_help("use '°x += n' to anchor accumulation above the nearest loop"))
                }
            }
            TokenKind::LBracket => {
                // Could be array destructure: [a, b] = expr
                // is_array_destructure() saves/restores state, so peek() still returns '[' after
                if self.is_array_destructure() {
                    self.parse_destructure_assign()
                } else {
                    let span = self.peek().span;
                    Err(Diagnostic::error("unexpected '[' at statement level")
                        .with_span(span)
                        .with_help("use '[a, b] = expr' for array destructuring"))
                }
            }
            // `#(name: n) = …` — destructuring a dictionary. The pattern is
            // written the way the literal is: if `#(` says "this is a
            // dictionary" when building one, it says the same when taking one
            // apart, and a reader should not have to remember that the two
            // sides of `=` spell it differently (GAP-ZYB-003/004).
            TokenKind::HashLParen => {
                if self.is_tuple_destructure() {
                    self.parse_destructure_assign()
                } else {
                    let span = self.peek().span;
                    Err(Diagnostic::error("unexpected '#(' at statement level")
                        .with_span(span)
                        .with_help("use '#(name: n) = expr' to destructure a dictionary"))
                }
            }
            TokenKind::LParen => {
                // Could be tuple destructure: (a, b) = expr or (name: n) = expr
                if self.is_tuple_destructure() {
                    self.parse_destructure_assign()
                } else {
                    let span = self.peek().span;
                    Err(Diagnostic::error("unexpected '(' at statement level")
                        .with_span(span)
                        .with_help("use '(a, b) = expr' for tuple destructuring"))
                }
            }
            TokenKind::BashOpen => {
                // BashExec as void statement: <\ expr... \> (side-effect only, result discarded)
                let expr = self.parse_expr()?;
                let span = expr.span();
                Ok(Statement::Expr(ExprStatement::new(expr, span)))
            }
            TokenKind::Eof => Err(Diagnostic::error("unexpected end of file")
                .with_span(token.span)),
            // Reached only when an import appears *after* a statement: the loop
            // in `parse` consumes the leading run of them, and everything left
            // arrives here. The generic arm below said `unexpected token:
            // ModuleImport` with `help: expected statement`, which names the
            // token and not the rule — and the rule was written nowhere else
            // either, while the browser engine ran the program happily (DM-12).
            TokenKind::ModuleImport => Err(Diagnostic::error(
                "imports must come before any statement")
                .with_span(token.span)
                .with_help("move this `<#` above the first statement in the file")),
            TokenKind::Error(msg) => Err(Diagnostic::error(msg.clone())
                .with_span(token.span)),
            // `s = s + 1  i = i + 1` on one line: the right-hand side of `=`
            // takes juxtaposition, so the `i` was read as one more operand of
            // `s + 1`, and the statement that reaches here starts at the second
            // `=`. The list of statements below offers an identifier — which
            // `i` is — so it did not help; say what happened (GLB-111). A name
            // just before an assignment that starts a statement was consumed by
            // the statement before it: that is the only way to be here.
            TokenKind::Assign
            | TokenKind::PlusAssign
            | TokenKind::MinusAssign
            | TokenKind::StarAssign
            | TokenKind::SlashAssign
            | TokenKind::SlashBangAssign
            | TokenKind::PercentAssign
            | TokenKind::CaretAssign
            | TokenKind::PlusPlus
            | TokenKind::MinusMinus
                if self.name_before_current().is_some() =>
            {
                let name = self.name_before_current().unwrap_or_default();
                Err(Diagnostic::error(format!(
                    "unexpected {}: '{}' was read as part of the expression before it",
                    token.kind.quoted(), name))
                    .with_span(token.span)
                    .with_help("a new statement starts on a new line, or after ';'"))
            }
            _ => Err(Diagnostic::error(format!("unexpected token: {}", token.kind.quoted()))
                .with_span(token.span)
                .with_help("expected statement (>>, <<, ?, ??, @, @!, @>, !?, <~, ¶, \\\\, or identifier)")),
        }
    }

    /// The name of the token just before the current one, comments skipped,
    /// when that token is a plain identifier.
    fn name_before_current(&self) -> Option<String> {
        let mut idx = self.current;
        while idx < self.tokens.len() && Self::is_comment(&self.tokens[idx]) {
            idx += 1;
        }
        self.tokens[..idx.min(self.tokens.len())]
            .iter()
            .rev()
            .find(|t| !Self::is_comment(t))
            .and_then(|t| match &t.kind {
                TokenKind::Ident(n) => Some(n.clone()),
                _ => None,
            })
    }

    /// Parse a block: { statements }
    fn parse_block(&mut self) -> Result<Block, Diagnostic> {
        let start_token = self.peek().clone();
        if !matches!(start_token.kind, TokenKind::LBrace) {
            return Err(Diagnostic::error("expected '{' to start block")
                .with_span(start_token.span)
                .with_help("blocks must be enclosed in braces"));
        }
        self.advance(); // consume {
        let marked = self.marked.len();

        let mut statements = Vec::new();

        while !matches!(self.peek().kind, TokenKind::RBrace) && !self.is_at_end() {
            self.marked.truncate(marked);
            let stmt_start = self.current;
            match self.parse_statement() {
                Ok(stmt) => {
                    // A function is free in a script or part of a module —
                    // never of a block (DM-23, decided 2026-08-19).
                    //
                    // Both engines already refused it, but only at the CALL, and
                    // with `undefined function: 'f'` about a function that is
                    // plainly there — a message that describes the symptom and
                    // hides the rule. The browser engine ran it, so a program
                    // written in the playground failed outside it.
                    if let Statement::FunctionDecl(f) = &stmt {
                        self.diagnostics.push(
                            Diagnostic::error(format!(
                                "a function cannot be declared inside a block: '{}' is free in a script or part of a module, not of a '?', '@' or function body",
                                f.name
                            ))
                            .with_span(f.span)
                            .with_help("move the declaration to the top level of the script or into a module"),
                        );
                    }
                    statements.push(stmt);
                    // Consume optional semicolon after statement
                    if matches!(self.peek().kind, TokenKind::Semicolon) {
                        self.advance();
                    }
                }
                Err(diag) => {
                    self.diagnostics.push(diag);
                    // Recover past the whole statement, not one token.
                    //
                    // Advancing by one meant the tail of a failed statement was
                    // parsed as if it were code, and each fragment produced its
                    // own error: one bad line in `corpus`-shaped source reported
                    // 22 of them, each with a `help:` listing every statement
                    // keyword. The real message was the first; the other 21 were
                    // the parser talking about its own leftovers, and they bury
                    // the one a reader can act on.
                    self.skip_statement(stmt_start, true);
                }
            }
        }

        self.marked.truncate(marked);
        let end_token = self.peek().clone();
        if !matches!(end_token.kind, TokenKind::RBrace) {
            // A string that never closed swallows whatever follows it, braces
            // included, so the brace this block is missing is one the reader
            // DID write — the string ate it. Blaming it sends them to fix a
            // correct line (GLB-038, decided 2026-09-23). Suppressed where it
            // is raised rather than filtered by its text afterwards: the
            // message inventory harvests string literals, and a comparison
            // against one reads exactly like a message of its own.
            // A string that never closed swallows whatever follows it, braces
            // included, so the brace this block is missing is one the reader
            // DID write — the string ate it, and blaming it sends them to fix a
            // correct line (GLB-038, decided 2026-09-23).
            //
            // The refusal is still raised, but carrying the SPAN of the lexer's
            // error token, which the filter at the end of `parse` already drops
            // as a cascade. Reusing that mechanism keeps this out of the message
            // inventory: a literal compared against a diagnostic reads exactly
            // like a diagnostic of its own, and the harvest cannot tell them
            // apart.
            if let Some(err_span) = self
                .tokens
                .iter()
                .find(|t| matches!(t.kind, TokenKind::Error(_)))
                .map(|t| t.span)
            {
                return Err(Diagnostic::error("expected '}' to close block")
                    .with_span(err_span)
                    .with_help("blocks must be enclosed in braces"));
            }
            return Err(Diagnostic::error("expected '}' to close block")
                .with_span(end_token.span)
                .with_help("blocks must be enclosed in braces"));
        }
        self.advance(); // consume }

        let span = start_token.span.to(&end_token.span);

        Ok(Block::new(statements, span))
    }

    // Parse an expression (supports comma for concatenation - lowest precedence)
    // Parse pipe expression: expr |> func(_)
    // Parse logical OR expression: ||
    // Parse logical AND expression: &&
    // Parse comparison expression: ==, <>, <, >, <=, >=
    // Parse addition/subtraction: +, -
    // Parse multiplication/division/modulo: *, /, %
    // Parse power/exponentiation: ^ (right-associative)

    /// Parse range expression: `start..end` and `start..end:step`.
    ///
    /// `..` binds looser than arithmetic and tighter than comparison: each of
    /// the three parts is an addition, so `@ i:r1 + 1..r2 - 1` runs from
    /// `r1 + 1` to `r2 - 1` (BUG-ZYE-009, decided by the author on 2026-12-07).
    /// It used to take each part as a postfix, which read that loop as
    /// `r1 + (1..r2) - 1` and refused it, while the browser engine read the
    /// parts as additions already. A range is still only an iterable: written
    /// anywhere else it is refused, at the same place as before.
    pub(crate) fn parse_range(&mut self) -> Result<Expr, Diagnostic> {
        let start = self.parse_addition()?;

        if !matches!(self.peek().kind, TokenKind::DotDot) {
            return Ok(start);
        }
        self.advance(); // consume ..
        let end = self.parse_addition()?;

        if matches!(self.peek().kind, TokenKind::Colon) {
            self.advance(); // consume :
            let step = self.parse_addition()?;
            let span = start.span().to(&step.span());
            Ok(Expr::Range(RangeExpr::with_step(
                Box::new(start),
                Box::new(end),
                Box::new(step),
                span,
            )))
        } else {
            let span = start.span().to(&end.span());
            Ok(Expr::Range(RangeExpr::new(Box::new(start), Box::new(end), span)))
        }
    }

    /// Parse unary + structural postfix only: `[]`, `.`, `()`.
    /// Stops before any `$X` collection operator.
    /// Used as the argument parser for binary collection ops so that
    /// `arr$+ 4$+ 5` chains as `(arr$+ 4)$+ 5` instead of `arr$+(4$+5)`.
    ///
    /// A leading unary takes the structural postfix with it: `arr$+ -v[1]`
    /// appends `-(v[1])` (GLB-145).
    pub(crate) fn parse_postfix_structural(&mut self) -> Result<Expr, Diagnostic> {
        self.parse_prefixed(|p| {
            let primary = p.parse_primary_expr()?;
            p.parse_structural_ops(primary)
        })
    }

    /// The structural postfix of `parse_postfix_structural`: `[]`, `.`, `()`.
    fn parse_structural_ops(&mut self, mut expr: Expr) -> Result<Expr, Diagnostic> {
        loop {
            match self.peek().kind {
                TokenKind::LBracket => {
                    if self.peek().span.start.line != expr.span().end.line { break; }
                    self.reject_chained_index(&expr)?;
                    if self.is_nav_index() {
                        expr = self.parse_nav_index(expr)?;
                    } else {
                        self.advance();
                        let index = self.parse_expr()?;
                        let close = self.peek().clone();
                        if !matches!(close.kind, TokenKind::RBracket) {
                            return Err(Diagnostic::error("expected ']' after index")
                                .with_span(close.span));
                        }
                        self.advance();
                        let span = expr.span().to(&close.span);
                        expr = Expr::Index(IndexExpr::new(Box::new(expr), Box::new(index), span));
                    }
                }
                TokenKind::Dot => {
                    self.advance();
                    let field_token = self.peek().clone();
                    let field_name = if let TokenKind::Ident(ref name) = field_token.kind {
                        name.clone()
                    } else {
                        return Err(Diagnostic::error("expected field name after '.'")
                            .with_span(field_token.span)
                            .with_help("member access requires a field name: object.field"));
                    };
                    self.advance();
                    let span = expr.span().to(&field_token.span);
                    expr = Expr::MemberAccess(zymbol_ast::MemberAccessExpr::new(
                        Box::new(expr), field_name, span,
                    ));
                }
                TokenKind::LParen => {
                    if matches!(expr.unwrap_group(), Expr::Literal(_)) { break; }
                    if self.peek().span.start.line != expr.span().end.line { break; }
                    self.advance();
                    let mut arguments = Vec::new();
                    let mut out_args: Vec<usize> = Vec::new();
                    if !matches!(self.peek().kind, TokenKind::RParen) {
                        loop {
                            arguments.push(self.parse_expr_juxt()?);
                            // `x<~` — the call-site output mark (REFERENCE.md L36)
                            if matches!(self.peek().kind, TokenKind::Return) {
                                self.advance();
                                out_args.push(arguments.len() - 1);
                            }
                            if matches!(self.peek().kind, TokenKind::Comma) {
                                self.advance();
                            } else {
                                break;
                            }
                        }
                    }
                    let rparen = self.peek().clone();
                    if !matches!(rparen.kind, TokenKind::RParen) {
                        return Err(Diagnostic::error("expected ')' after arguments")
                            .with_span(rparen.span));
                    }
                    self.advance();
                    let span = expr.span().to(&rparen.span);
                    expr = Expr::FunctionCall(FunctionCallExpr::new_with_out_args(
                        Box::new(expr), arguments, out_args, span,
                    ));
                }
                _ => break,
            }
        }
        Ok(expr)
    }

    /// Parse postfix expressions (indexing, member access, function calls)
    /// Also handles unary operators (-x, !x, +x), which apply to the operand
    /// with its postfix: `-v[1]` is `-(v[1])` (GLB-145)
    pub(crate) fn parse_postfix(&mut self) -> Result<Expr, Diagnostic> {
        self.parse_unary()
    }

    /// Every postfix operation on `expr`: indexing, member access, calls, and
    /// the `$` and `#?` operators.
    pub(crate) fn parse_postfix_ops(&mut self, mut expr: Expr) -> Result<Expr, Diagnostic> {
        // The two loops below alternate: a `(` on the same line after a `$`
        // operation is a call on its result, as it already was inside `>>` and
        // in zyjs — the statement used to end there in an assignment, and
        // `x = a$? 1 (2)` was refused as a stray `(` (GLB-086, decided 2026-10-03).
        'postfix: loop {
            // Handle indexing, member access, and chained function calls: arr[index], obj.field, func(args)
            loop {
                match self.peek().kind {
                    TokenKind::LBracket => {
                        // Only treat '[' as a postfix index if it's on the same line.
                        // A '[' on a new line is either a new statement or an array destructure.
                        if self.peek().span.start.line != expr.span().end.line {
                            break;
                        }
                        self.reject_chained_index(&expr)?;
                        if self.is_nav_index() {
                            expr = self.parse_nav_index(expr)?;
                        } else {
                            self.advance(); // consume [

                            let index = self.parse_expr()?;

                            let close_token = self.peek().clone();
                            if !matches!(close_token.kind, TokenKind::RBracket) {
                                return Err(Diagnostic::error("expected ']' after index")
                                    .with_span(close_token.span)
                                    .with_help("array indexing must use brackets: arr[index]"));
                            }
                            self.advance(); // consume ]

                            let span = expr.span().to(&close_token.span);
                            expr = Expr::Index(IndexExpr::new(Box::new(expr), Box::new(index), span));
                        }
                    }
                    TokenKind::Dot => {
                        self.advance(); // consume .

                        // Expect identifier (field name)
                        let field_token = self.peek().clone();
                        let field_name = if let TokenKind::Ident(ref name) = field_token.kind {
                            name.clone()
                        } else {
                            return Err(Diagnostic::error("expected field name after '.'")
                                .with_span(field_token.span)
                                .with_help("member access requires a field name: object.field"));
                        };
                        self.advance(); // consume identifier

                        let span = expr.span().to(&field_token.span);
                        expr = Expr::MemberAccess(zymbol_ast::MemberAccessExpr::new(
                            Box::new(expr),
                            field_name,
                            span,
                        ));
                    }
                    TokenKind::LParen => {
                        // Chained function call: expr(args) — only if on the same line.
                        // A '(' on a new line starts a new statement (e.g. destructure pattern),
                        // not a chained call.
                        // Literals (strings, numbers, bools, chars) are never callable.
                        if matches!(expr.unwrap_group(), Expr::Literal(_)) {
                            break;
                        }
                        if self.peek().span.start.line != expr.span().end.line {
                            break;
                        }
                        self.advance(); // consume (

                        // Parse arguments
                        let mut arguments = Vec::new();
                        let mut out_args: Vec<usize> = Vec::new();

                        if !matches!(self.peek().kind, TokenKind::RParen) {
                            loop {
                                arguments.push(self.parse_expr_juxt()?);
                                // `x<~` — the call-site output mark (REFERENCE.md L36)
                                if matches!(self.peek().kind, TokenKind::Return) {
                                    self.advance();
                                    out_args.push(arguments.len() - 1);
                                }

                                if matches!(self.peek().kind, TokenKind::Comma) {
                                    self.advance(); // consume ,
                                    continue;
                                } else {
                                    break;
                                }
                            }
                        }

                        // Expect )
                        let rparen_token = self.peek().clone();
                        if !matches!(rparen_token.kind, TokenKind::RParen) {
                            return Err(Diagnostic::error("expected ')' after function arguments")
                                .with_span(rparen_token.span)
                                .with_help("function call syntax: expr(arg1, arg2, ...)"));
                        }
                        self.advance(); // consume )

                        let span = expr.span().to(&rparen_token.span);
                        expr = Expr::FunctionCall(FunctionCallExpr::new_with_out_args(
                            Box::new(expr),
                            arguments,
                            out_args,
                            span,
                        ));
                    }
                    _ => break,
                }
            }

            // Handle collection operators (postfix): $#, $+, $-, $?, $~, $[..], $>, $|, $<
            loop {
                let token = self.peek().clone();
                match token.kind {
                    TokenKind::DollarHash => {
                        expr = self.parse_collection_length(expr)?;
                    }
                    TokenKind::DollarPlus => {
                        expr = self.parse_collection_append(expr)?;
                    }
                    TokenKind::DollarPlusLBracket => {
                        expr = self.parse_collection_insert(expr)?;
                    }
                    TokenKind::DollarMinus => {
                        expr = self.parse_collection_remove(expr)?;
                    }
                    TokenKind::DollarMinusLBracket => {
                        expr = self.parse_collection_remove_positional(expr)?;
                    }
                    TokenKind::DollarQuestion => {
                        expr = self.parse_collection_contains(expr)?;
                    }
                    TokenKind::DollarQuestionQuestion => {
                        expr = self.parse_string_find_positions(expr)?;
                    }
                    TokenKind::DollarPlusPlus => {
                        expr = self.parse_string_insert(expr)?;
                    }
                    TokenKind::DollarMinusMinus => {
                        expr = self.parse_collection_remove_all(expr)?;
                    }
                    TokenKind::DollarTildeTilde => {
                        expr = self.parse_string_replace(expr)?;
                    }
                    TokenKind::DollarSlash => {
                        expr = self.parse_string_split(expr)?;
                    }
                    TokenKind::DollarStar => {
                        expr = self.parse_string_repeat(expr)?;
                    }
                    TokenKind::DollarTilde => {
                        expr = self.parse_collection_update(expr)?;
                    }
                    TokenKind::DollarLBracket => {
                        expr = self.parse_collection_slice(expr)?;
                    }
                    TokenKind::DollarGt => {
                        expr = self.parse_collection_map(expr)?;
                    }
                    TokenKind::DollarPipe => {
                        expr = self.parse_collection_filter(expr)?;
                    }
                    TokenKind::DollarLt => {
                        expr = self.parse_collection_reduce(expr)?;
                    }
                    TokenKind::DollarCaretPlus => {
                        expr = self.parse_collection_sort(expr, true)?;
                    }
                    TokenKind::DollarCaretMinus => {
                        expr = self.parse_collection_sort(expr, false)?;
                    }
                    TokenKind::DollarCaret => {
                        expr = self.parse_collection_sort_custom(expr)?;
                    }
                    TokenKind::HashQuestion => {
                        // Type metadata operator: expr#?
                        let start_span = expr.span();
                        self.advance(); // consume #?
                        let span = start_span.to(&token.span);
                        expr = Expr::TypeMetadata(TypeMetadataExpr::new(Box::new(expr), span));
                    }
                    TokenKind::DollarExclaim => {
                        // Error check operator: expr$!
                        let start_span = expr.span();
                        self.advance(); // consume $!
                        let span = start_span.to(&token.span);
                        expr = Expr::ErrorCheck(zymbol_ast::ErrorCheckExpr::new(Box::new(expr), span));
                    }
                    TokenKind::DollarExclaimExclaim => {
                        // Error propagate operator: expr$!!
                        let start_span = expr.span();
                        self.advance(); // consume $!!
                        let span = start_span.to(&token.span);
                        expr = Expr::ErrorPropagate(zymbol_ast::ErrorPropagateExpr::new(Box::new(expr), span));
                    }
                    _ => break,
                }
            }

            // `[` and `.` the same (GLB-184): `y = v#?[1]` was refused where
            // `>> v#?[1]` and the browser's engines read it.
            let next = self.peek();
            let goes_on = match next.kind {
                TokenKind::LParen => !matches!(expr.unwrap_group(), Expr::Literal(_)),
                TokenKind::LBracket | TokenKind::Dot => true,
                _ => false,
            };
            if goes_on && next.span.start.line == expr.span().end.line {
                continue 'postfix;
            }
            break 'postfix;
        }

        Ok(expr)
    }

    /// Parse postfix expressions WITHOUT function calls (for pipe operator callable)
    /// Handles: indexing, member access, collection operators, but NOT function calls
    fn parse_postfix_without_calls(&mut self) -> Result<Expr, Diagnostic> {
        // Parse primary expression but skip function call syntax
        // We need to handle: identifiers, parenthesized expressions, lambdas, literals
        // But NOT: identifier(...) or expr(...) function calls
        let mut expr = match self.peek().kind {
            TokenKind::LParen => {
                // Could be lambda or grouped expression
                if self.is_lambda_start() {
                    self.parse_lambda()?
                } else {
                    // Grouped expression — preserve the user's parens
                    let lparen = self.advance(); // consume (
                    let inner = self.parse_expr()?;
                    if !matches!(self.peek().kind, TokenKind::RParen) {
                        return Err(Diagnostic::error("expected ')' after expression")
                            .with_span(self.peek().span));
                    }
                    let rparen = self.advance(); // consume )
                    let span = lparen.span.to(&rparen.span);
                    Expr::Group(zymbol_ast::GroupExpr::new(Box::new(inner), span))
                }
            }
            TokenKind::Ident(_) => {
                // Check for lambda: x -> expr
                if self.peek_ahead(1).is_some_and(|t| matches!(t.kind, TokenKind::Arrow)) {
                    self.parse_lambda()?
                } else {
                    // Simple identifier - DON'T parse function call
                    let token = self.peek().clone();
                    let name = if let TokenKind::Ident(name) = &token.kind {
                        name.clone()
                    } else {
                        unreachable!()
                    };
                    self.advance();
                    Expr::Identifier(IdentifierExpr::new(name, token.span))
                }
            }
            _ => {
                // For other cases, a unary over a bare primary: the postfix,
                // without calls, is the loop below (a callable is never negated)
                self.parse_prefixed(|p| p.parse_primary_expr())?
            }
        };

        // Handle indexing and member access (same line only), but NOT function calls
        loop {
            let token = self.peek().clone();
            match token.kind {
                TokenKind::LBracket => {
                    // Only treat '[' as a postfix index if it's on the same line.
                    if self.peek().span.start.line != expr.span().end.line {
                        break;
                    }
                    self.reject_chained_index(&expr)?;
                    if self.is_nav_index() {
                        expr = self.parse_nav_index(expr)?;
                    } else {
                        self.advance(); // consume [

                        let index = self.parse_expr()?;

                        let close_token = self.peek().clone();
                        if !matches!(close_token.kind, TokenKind::RBracket) {
                            return Err(Diagnostic::error("expected ']' after index")
                                .with_span(close_token.span)
                                .with_help("array indexing must use brackets: arr[index]"));
                        }
                        self.advance(); // consume ]

                        let span = expr.span().to(&close_token.span);
                        expr = Expr::Index(IndexExpr::new(Box::new(expr), Box::new(index), span));
                    }
                }
                TokenKind::Dot => {
                    self.advance(); // consume .

                    // Expect identifier (field name)
                    let field_token = self.peek().clone();
                    let field_name = if let TokenKind::Ident(ref name) = field_token.kind {
                        name.clone()
                    } else {
                        return Err(Diagnostic::error("expected field name after '.'")
                            .with_span(field_token.span)
                            .with_help("member access requires a field name: object.field"));
                    };
                    self.advance(); // consume identifier

                    let span = expr.span().to(&field_token.span);
                    expr = Expr::MemberAccess(zymbol_ast::MemberAccessExpr::new(
                        Box::new(expr),
                        field_name,
                        span,
                    ));
                }
                // Note: We intentionally skip TokenKind::LParen (function calls) here
                // Collection operators
                TokenKind::DollarHash => {
                    expr = self.parse_collection_length(expr)?;
                }
                TokenKind::DollarPlus => {
                    expr = self.parse_collection_append(expr)?;
                }
                TokenKind::DollarMinus => {
                    expr = self.parse_collection_remove(expr)?;
                }
                TokenKind::DollarTilde => {
                    expr = self.parse_collection_update(expr)?;
                }
                TokenKind::DollarQuestion => {
                    expr = self.parse_collection_contains(expr)?;
                }
                TokenKind::DollarQuestionQuestion => {
                    expr = self.parse_string_find_positions(expr)?;
                }
                TokenKind::DollarPlusPlus => {
                    expr = self.parse_string_insert(expr)?;
                }
                TokenKind::DollarMinusMinus => {
                    expr = self.parse_collection_remove_all(expr)?;
                }
                TokenKind::DollarTildeTilde => {
                    expr = self.parse_string_replace(expr)?;
                }
                TokenKind::DollarSlash => {
                    expr = self.parse_string_split(expr)?;
                }
                TokenKind::DollarStar => {
                    expr = self.parse_string_repeat(expr)?;
                }
                TokenKind::DollarLBracket => {
                    expr = self.parse_collection_slice(expr)?;
                }
                TokenKind::DollarGt => {
                    expr = self.parse_collection_map(expr)?;
                }
                TokenKind::DollarPipe => {
                    expr = self.parse_collection_filter(expr)?;
                }
                TokenKind::DollarLt => {
                    expr = self.parse_collection_reduce(expr)?;
                }
                TokenKind::DollarPlusLBracket => {
                    expr = self.parse_collection_insert(expr)?;
                }
                TokenKind::DollarMinusLBracket => {
                    expr = self.parse_collection_remove_positional(expr)?;
                }
                TokenKind::DollarCaretPlus => {
                    expr = self.parse_collection_sort(expr, true)?;
                }
                TokenKind::DollarCaretMinus => {
                    expr = self.parse_collection_sort(expr, false)?;
                }
                TokenKind::DollarCaret => {
                    expr = self.parse_collection_sort_custom(expr)?;
                }
                TokenKind::HashQuestion => {
                    let start_span = expr.span();
                    self.advance(); // consume #?
                    let span = start_span.to(&token.span);
                    expr = Expr::TypeMetadata(TypeMetadataExpr::new(Box::new(expr), span));
                }
                TokenKind::DollarExclaim => {
                    let start_span = expr.span();
                    self.advance(); // consume $!
                    let span = start_span.to(&token.span);
                    expr = Expr::ErrorCheck(zymbol_ast::ErrorCheckExpr::new(Box::new(expr), span));
                }
                TokenKind::DollarExclaimExclaim => {
                    let start_span = expr.span();
                    self.advance(); // consume $!!
                    let span = start_span.to(&token.span);
                    expr = Expr::ErrorPropagate(zymbol_ast::ErrorPropagateExpr::new(Box::new(expr), span));
                }
                _ => break,
            }
        }

        Ok(expr)
    }

    // Parse unary expression: !, -, +

    /// Parse a primary expression (literals, identifiers)
    fn parse_primary_expr(&mut self) -> Result<Expr, Diagnostic> {
        let token = self.peek().clone();

        match &token.kind {
            TokenKind::String(s) => {
                let s = s.clone();
                self.advance(); // consume string
                Ok(Expr::Literal(LiteralExpr::new(
                    Literal::String(s),
                    token.span,
                )))
            }
            TokenKind::StringInterpolated(parts) => {
                // Reconstruct "{var}" form — stored as InterpolatedString so the
                // interpreter resolves variables at runtime without touching plain strings
                let mut reconstructed = String::new();
                for part in parts {
                    match part {
                        StringPart::Text(t) => reconstructed.push_str(t),
                        StringPart::Variable(v) => {
                            reconstructed.push('{');
                            reconstructed.push_str(v);
                            reconstructed.push('}');
                        }
                    }
                }
                self.advance(); // consume interpolated string token
                Ok(Expr::Literal(LiteralExpr::new(
                    Literal::InterpolatedString(reconstructed),
                    token.span,
                )))
            }
            TokenKind::Integer(n) => {
                let n = *n;
                self.advance(); // consume integer
                Ok(Expr::Literal(LiteralExpr::new(Literal::Int(n), token.span)))
            }
            TokenKind::Float(f) => {
                let f = *f;
                self.advance(); // consume float
                Ok(Expr::Literal(LiteralExpr::new(Literal::Float(f), token.span)))
            }
            TokenKind::Char(c) => {
                let c = *c;
                self.advance(); // consume char
                Ok(Expr::Literal(LiteralExpr::new(Literal::Char(c), token.span)))
            }
            TokenKind::Boolean(b) => {
                let b = *b;
                self.advance(); // consume boolean
                Ok(Expr::Literal(LiteralExpr::new(
                    Literal::Bool(b),
                    token.span,
                )))
            }
            TokenKind::Ident(name) => {
                let name = name.clone();
                let span_start = token.span;

                // Check for single-param lambda BEFORE consuming: x -> expr
                if let Some(next_token) = self.peek_ahead(1) {
                    if matches!(next_token.kind, TokenKind::Arrow) {
                        // This is a lambda with single parameter
                        return self.parse_lambda();
                    }
                }

                self.advance(); // consume identifier

                // Check for module function call: module::function(...)
                if matches!(self.peek().kind, TokenKind::ScopeResolution) {
                    self.advance(); // consume ::

                    // Parse function name
                    let func_name = match &self.peek().kind {
                        TokenKind::Ident(func_name) => {
                            let func_name = func_name.clone();
                            self.advance();
                            func_name
                        }
                        _ => {
                            return Err(Diagnostic::error("expected function name after '::'")
                                .with_span(self.peek().span))
                        }
                    };

                    // Expect (
                    if !matches!(self.peek().kind, TokenKind::LParen) {
                        return Err(Diagnostic::error("expected '(' for module function call")
                            .with_span(self.peek().span)
                            .with_help("module function call syntax: module::function(args)"));
                    }
                    self.advance(); // consume (

                    // Parse arguments
                    let mut arguments = Vec::new();
                    let mut out_args: Vec<usize> = Vec::new();
                    if !matches!(self.peek().kind, TokenKind::RParen) {
                        loop {
                            arguments.push(self.parse_expr_juxt()?);
                            // `x<~` — the call-site output mark (REFERENCE.md L36)
                            if matches!(self.peek().kind, TokenKind::Return) {
                                self.advance();
                                out_args.push(arguments.len() - 1);
                            }

                            if matches!(self.peek().kind, TokenKind::Comma) {
                                self.advance(); // consume ,
                                continue;
                            } else {
                                break;
                            }
                        }
                    }

                    // Expect )
                    let rparen_token = self.peek().clone();
                    if !matches!(rparen_token.kind, TokenKind::RParen) {
                        return Err(Diagnostic::error("expected ')' after function arguments")
                            .with_span(rparen_token.span)
                            .with_help("module function call syntax: module::function(arg1, arg2, ...)"));
                    }
                    self.advance(); // consume )

                    let span = span_start.to(&rparen_token.span);

                    // Create a module member access as the callable: module::func
                    let module_ident = Expr::Identifier(IdentifierExpr::new(name, span_start));
                    let member_access = Expr::MemberAccess(zymbol_ast::MemberAccessExpr::new_module(
                        Box::new(module_ident),
                        func_name,
                        span_start.to(&self.tokens[self.current - 2].span), // Up to func_name
                    ));

                    Ok(Expr::FunctionCall(FunctionCallExpr::new_with_out_args(
                        Box::new(member_access),
                        arguments,
                        out_args,
                        span,
                    )))
                }
                // Check for regular function call: name(...) — only if ( is on the same line.
                // A '(' on a new line starts a new statement (e.g. tuple destructure),
                // not a function call. Same guard as in parse_postfix.
                else if matches!(self.peek().kind, TokenKind::LParen)
                    && self.peek().span.start.line == span_start.start.line
                {
                    self.advance(); // consume (

                    // Parse arguments
                    let mut arguments = Vec::new();
                    let mut out_args: Vec<usize> = Vec::new();

                    if !matches!(self.peek().kind, TokenKind::RParen) {
                        loop {
                            arguments.push(self.parse_expr_juxt()?);
                            // `x<~` — the call-site output mark (REFERENCE.md L36)
                            if matches!(self.peek().kind, TokenKind::Return) {
                                self.advance();
                                out_args.push(arguments.len() - 1);
                            }

                            if matches!(self.peek().kind, TokenKind::Comma) {
                                self.advance(); // consume ,
                                continue;
                            } else {
                                break;
                            }
                        }
                    }

                    // Expect )
                    let rparen_token = self.peek().clone();
                    if !matches!(rparen_token.kind, TokenKind::RParen) {
                        return Err(Diagnostic::error("expected ')' after function arguments")
                            .with_span(rparen_token.span)
                            .with_help("function call syntax: name(arg1, arg2, ...)"));
                    }
                    self.advance(); // consume )

                    let span = span_start.to(&rparen_token.span);

                    // Create identifier as callable
                    let callable = Expr::Identifier(IdentifierExpr::new(name, span_start));

                    Ok(Expr::FunctionCall(FunctionCallExpr::new_with_out_args(
                        Box::new(callable),
                        arguments,
                        out_args,
                        span,
                    )))
                } else {
                    // Just an identifier
                    Ok(Expr::Identifier(IdentifierExpr::new(name, span_start)))
                }
            }
            TokenKind::HotIdent(name) => {
                // Hot identifier in expression context: x° — marks hot for auto-init in nearest @ scope
                let name = name.clone();
                self.advance();
                self.marked.push((name.clone(), zymbol_ast::HotAnchor::Loop));
                Ok(Expr::Identifier(IdentifierExpr::new_hot(name, token.span)))
            }
            TokenKind::PreHotIdent(name) => {
                // Pre-hot identifier in expression context: °x — auto-init in scope above nearest @
                let name = name.clone();
                self.advance();
                self.marked.push((name.clone(), zymbol_ast::HotAnchor::Above));
                Ok(Expr::Identifier(IdentifierExpr::new_pre_hot(name, token.span)))
            }
            TokenKind::LParen => {
                // Parse grouped expression (expr), tuple (expr, expr, ...), named tuple (name: expr, ...), or lambda (a, b) -> expr

                // Check if it's a lambda with multiple params: (a, b, c) -> expr
                // We need to lookahead to detect the pattern
                if self.is_lambda_start() {
                    return self.parse_lambda();
                }

                // Delegate to collections module for tuple/grouped parsing
                self.parse_tuple_or_grouped()
            }
            TokenKind::LBracket => {
                // Parse array literal: [expr1, expr2, ...]
                self.parse_array_literal()
            }
            // `#(…)` — dictionary literal (GAP-ZYB-003/004). The mark says
            // which of the two things the parentheses open, so `#()` is the
            // empty dictionary and no lookahead decides anything.
            TokenKind::HashLParen => self.parse_dict_literal(),
            // `##_` — the Unit literal (GAP-ZYB-009).
            //
            // Unit was the only type in the language whose value could not be
            // written: a function without `<~` returns it, `json::decode("null")`
            // produces it and a `NULL` column arrives as it, and there was no
            // way to name what had arrived. Asking took destructuring the type
            // reflection, and the obvious way to do that was wrong — the count
            // is 0 for an empty string, an empty array and an empty dictionary
            // as well.
            //
            // No new mark: `##_` is already the Unit type symbol and already the
            // "any kind" mark in `:! ##_`, and both are the reading `_` has
            // everywhere — the one that is not specified.
            TokenKind::HashHashUnderscore => {
                let span = self.peek().span;
                self.advance();
                Ok(Expr::Literal(zymbol_ast::LiteralExpr {
                    value: zymbol_common::Literal::Unit,
                    span,
                }))
            }
            // `##Kind("message")` — an error value (GAP-GOL-003). `##` then a
            // name is the error kind, as in `:! ##Parse`; in an expression it
            // needs its message, and the whole mark is written together.
            TokenKind::Hash
                if matches!(self.peek_ahead(1).map(|t| t.kind.clone()), Some(TokenKind::Hash))
                    && matches!(self.peek_ahead(2).map(|t| t.kind.clone()),
                                Some(TokenKind::Ident(_))) =>
            {
                self.parse_error_construct()
            }
            // `#[…]` — declared-mixed array (decision 15). A bare `#` at
            // expression position is otherwise the module mark, and `#` followed
            // by `[` is unambiguous.
            TokenKind::Hash
                if matches!(self.peek_ahead(1).map(|t| t.kind.clone()),
                            Some(TokenKind::LBracket)) =>
            {
                self.parse_mixed_array_literal()
            }
            TokenKind::DoubleQuestion => {
                // Parse match expression: ?? expr { cases }
                self.parse_match_expr()
            }
            TokenKind::HashPipe => {
                // Parse numeric evaluation: #|expr|
                self.parse_numeric_eval()
            }
            TokenKind::HashHashDot => {
                // Cast to Float: ##.expr
                let start = self.peek().span;
                self.advance(); // consume ##.
                let expr = self.parse_postfix()?;
                let span = start.to(&expr.span());
                Ok(Expr::NumericCast(NumericCastExpr::new(CastKind::ToFloat, Box::new(expr), span)))
            }
            TokenKind::HashHashHash => {
                // Cast to Int rounding: ###expr
                let start = self.peek().span;
                self.advance(); // consume ###
                let expr = self.parse_postfix()?;
                let span = start.to(&expr.span());
                Ok(Expr::NumericCast(NumericCastExpr::new(CastKind::ToIntRound, Box::new(expr), span)))
            }
            TokenKind::HashHashBang => {
                // Cast to Int truncating: ##!expr
                let start = self.peek().span;
                self.advance(); // consume ##!
                let expr = self.parse_postfix()?;
                let span = start.to(&expr.span());
                Ok(Expr::NumericCast(NumericCastExpr::new(CastKind::ToIntTrunc, Box::new(expr), span)))
            }
            TokenKind::HashHashApos => {
                // `##'expr` was the cast from a code to its character (GLB-109,
                // v0.0.10) and was removed in v0.0.12 (D-24): the base family
                // is the one door between a character and its code, `|n|`
                // and `#|c|` (D-25). `<< ##' "msg" c` never reaches here: the input
                // statement reads its typespec — the type symbol — first.
                let span = self.peek().span;
                Err(Diagnostic::error(
                    "the cast '##'' does not exist: it was removed in v0.0.12",
                )
                .with_span(span)
                .with_help("a code becomes its character with |n|, and a character its code with #|c|"))
            }
            TokenKind::HashDot => {
                // Parse round expression: #.N|expr|
                self.parse_round_expr()
            }
            TokenKind::HashExclaim => {
                // Parse truncate expression: #!N|expr|
                self.parse_trunc_expr()
            }
            TokenKind::HashComma => {
                // Parse thousands format: #,|expr| or #,.N|expr| or #,!N|expr|
                self.parse_format_expr(FormatKind::Thousands)
            }
            TokenKind::HashCaret => {
                // Parse scientific notation format: #^|expr| or #^.N|expr| or #^!N|expr|
                self.parse_format_expr(FormatKind::Scientific)
            }
            TokenKind::BaseBinary => {
                // Parse binary base conversion: 0b|expr|
                self.parse_base_conversion(BasePrefix::Binary)
            }
            TokenKind::BaseOctal => {
                // Parse octal base conversion: 0o|expr|
                self.parse_base_conversion(BasePrefix::Octal)
            }
            TokenKind::BaseDecimal => {
                // Parse decimal base conversion: 0d|expr|
                self.parse_base_conversion(BasePrefix::Decimal)
            }
            TokenKind::BaseHex => {
                // Parse hexadecimal base conversion: 0x|expr|
                self.parse_base_conversion(BasePrefix::Hex)
            }
            TokenKind::Pipe => {
                // The bare bars: |expr| is the character (D-25)
                self.parse_base_conversion(BasePrefix::Char)
            }
            TokenKind::ExecuteCommand(_) => {
                // Parse execute expression: </ file.zy />
                self.parse_execute_expr()
            }
            TokenKind::BashOpen => {
                // Parse bash execute expression: <\ expr... \>
                self.parse_bash_exec_expr()
            }
            TokenKind::OutputQuery => {
                let span = self.advance().span;
                Ok(Expr::TerminalSize(zymbol_ast::TerminalSizeExpr { span }))
            }
            TokenKind::Eof => Err(Diagnostic::error("expected expression, found end of file")
                .with_span(token.span)),
            // D4: a range is only an iterable. A `..` where an expression
            // should start means one was written where it cannot be — `>> 1..3`
            // reaches here with the `1` already taken as an item — and the
            // sentence names the mistake, not the token. It is the one the
            // type checker gives `x = 1..3`, and the one zyjs gives here.
            TokenKind::Hash if self.type_symbol_ahead().is_some() => Err(self.type_symbol_refused()),
            TokenKind::DotDot => Err(Diagnostic::error("ranges can only be used in for-each loops")
                .with_span(token.span)
                .with_help("write '@ name:a..b { … }'; a range is not a value")),
            _ => Err(Diagnostic::error(format!(
                "expected expression, found {}",
                token.kind.quoted()
            ))
            .with_span(token.span)),
        }
    }

    /// The type symbol written here, `##]` and its kin, when the lexer has no
    /// token for it: a `#`, another right after it, and the marks that name the type.
    fn type_symbol_ahead(&self) -> Option<String> {
        let (a, b) = (self.peek(), self.peek_ahead(1)?);
        let touch = |x: &Token, y: &Token| x.span.end.byte_offset == y.span.start.byte_offset;
        if a.kind != TokenKind::Hash || !touch(a, b) {
            return None;
        }
        let closed = |open: &Token, close: Option<&Token>| {
            matches!(close, Some(c) if c.kind == TokenKind::RParen && touch(open, c))
        };
        match b.kind {
            TokenKind::HashQuestion => Some("##?".to_string()),
            TokenKind::HashLParen => {
                Some(if closed(b, self.peek_ahead(2)) { "##()" } else { "##(" }.to_string())
            }
            TokenKind::Hash => {
                let c = self.peek_ahead(2)?;
                let names_a_type = matches!(c.kind, TokenKind::RBracket | TokenKind::LBracket
                    | TokenKind::RParen | TokenKind::Arrow);
                (names_a_type && touch(b, c)).then(|| format!("##{}", c.kind.spelling()))
            }
            _ => None,
        }
    }

    /// `t == ##]` (IDEA-TET-007): the symbols `#?` answers with are text, and are
    /// compared as text. Two of them end a bracket and two open one, so they are
    /// not free to be literals.
    fn type_symbol_refused(&self) -> Diagnostic {
        let symbol = self.type_symbol_ahead().unwrap_or_default();
        Diagnostic::error(format!("'{symbol}' is a type symbol, and is written as text"))
            .with_span(self.peek().span)
            .with_help(format!("what '#?' answers is a String: (x#?)[1] == \"{symbol}\""))
    }

    // Parse array literal: [expr1, expr2, ...]


    /// Check if a token is a comment
    fn is_comment(token: &Token) -> bool {
        matches!(token.kind, TokenKind::LineComment(_) | TokenKind::BlockComment(_))
    }

    /// Skip over comment tokens from current position
    fn skip_comments(&mut self) {
        while self.current < self.tokens.len() && Self::is_comment(&self.tokens[self.current]) {
            self.current += 1;
        }
    }

    /// Peek at current token (skipping comments)
    fn peek(&self) -> &Token {
        let mut idx = self.current;
        while idx < self.tokens.len() && Self::is_comment(&self.tokens[idx]) {
            idx += 1;
        }
        if idx < self.tokens.len() {
            &self.tokens[idx]
        } else {
            &self.tokens[self.tokens.len() - 1] // EOF
        }
    }

    /// Peek ahead at token at offset from current position (skipping comments)
    /// `##Kind("message")`. Called with the first `#` current and `#`, a name
    /// after it (checked by the caller).
    fn parse_error_construct(&mut self) -> Result<Expr, Diagnostic> {
        let first = self.advance().clone(); // #
        let second = self.advance().clone(); // #
        let name_tok = self.advance().clone();
        let kind = match &name_tok.kind {
            TokenKind::Ident(n) => n.clone(),
            _ => unreachable!(), // the caller checked it is a name
        };
        let together = second.span.start.byte_offset == first.span.end.byte_offset
            && name_tok.span.start.byte_offset == second.span.end.byte_offset;
        let open = self.peek().clone();
        if !together
            || !matches!(open.kind, TokenKind::LParen)
            || open.span.start.byte_offset != name_tok.span.end.byte_offset
        {
            return Err(Diagnostic::error(format!(
                "an error kind in an expression builds an error value, and needs its message: ##{kind}(\"…\")"))
                .with_span(first.span.to(&name_tok.span))
                .with_help(format!(
                    "write it together, with the message in parentheses: ##{kind}(\"what went wrong\") — `:! ##{kind}` is where a kind stands alone")));
        }
        self.advance(); // (
        // A delimited position, like a call argument: `##Parse("line " n)`.
        let message = self.parse_expr_juxt()?;
        let close = self.peek().clone();
        if !matches!(close.kind, TokenKind::RParen) {
            return Err(Diagnostic::error("expected ')' to close the error's message")
                .with_span(close.span)
                .with_help(format!("an error value is written ##{kind}(\"message\")")));
        }
        self.advance();
        Ok(Expr::ErrorConstruct(zymbol_ast::ErrorConstructExpr {
            kind,
            message: Box::new(message),
            span: first.span.to(&close.span),
        }))
    }

    fn peek_ahead(&self, offset: usize) -> Option<&Token> {
        let mut idx = self.current;
        let mut non_comment_count = 0;

        while idx < self.tokens.len() {
            if !Self::is_comment(&self.tokens[idx]) {
                if non_comment_count == offset {
                    return Some(&self.tokens[idx]);
                }
                non_comment_count += 1;
            }
            idx += 1;
        }
        None
    }

    /// Advance to next token and return the current one (skipping comments)
    fn advance(&mut self) -> Token {
        self.skip_comments();
        let token = self.tokens[self.current].clone();
        if !self.is_at_end() {
            self.current += 1;
            self.skip_comments();
        }
        token
    }

    /// The span of the last token consumed, comments aside.
    pub(crate) fn last_consumed_span(&self) -> zymbol_span::Span {
        let mut idx = self.current;
        while idx > 0 {
            idx -= 1;
            if !Self::is_comment(&self.tokens[idx]) {
                return self.tokens[idx].span;
            }
        }
        self.tokens[0].span
    }

    /// Check if at end of tokens
    fn is_at_end(&self) -> bool {
        matches!(self.peek().kind, TokenKind::Eof)
    }

    /// Check if current position is at start of a parenthesized lambda.
    /// Pattern: `( [identifier [, identifier]*] ) ->`
    ///
    /// The parameter list may be empty: `() -> body` is a thunk. Nothing else
    /// in the language spells `()`, so there is no ambiguity to resolve — the
    /// empty tuple is not a value, and a call's parentheses always follow a
    /// callable. `parse_lambda` already built an empty `params` for this shape;
    /// until v0.0.9 this predicate refused to hand it the input, which is why
    /// `() -> { }` parsed in `zymbol.js` and in zyml (retired) but not here.
    fn is_lambda_start(&mut self) -> bool {
        // Must start with (
        if !matches!(self.peek().kind, TokenKind::LParen) {
            return false;
        }

        // Save current position for backtracking
        let checkpoint = self.current;

        self.advance(); // consume (

        // Check if we have identifier(s) followed by ->
        let mut is_lambda = false;

        // Zero-parameter lambda: `() ->`
        if matches!(self.peek().kind, TokenKind::RParen) {
            self.advance(); // consume )
            is_lambda = matches!(self.peek().kind, TokenKind::Arrow);
            self.current = checkpoint;
            return is_lambda;
        }

        // One or more parameters
        if matches!(self.peek().kind, TokenKind::Ident(_)) {
            loop {
                if !matches!(self.peek().kind, TokenKind::Ident(_)) {
                    break;
                }
                self.advance(); // consume identifier

                if matches!(self.peek().kind, TokenKind::Comma) {
                    self.advance(); // consume comma
                    // Continue to next parameter
                } else if matches!(self.peek().kind, TokenKind::RParen) {
                    self.advance(); // consume )
                    // Check for ->
                    if matches!(self.peek().kind, TokenKind::Arrow) {
                        is_lambda = true;
                    }
                    break;
                } else if matches!(self.peek().kind, TokenKind::Arrow) {
                    // Single param lambda in parens: (x -> expr)
                    is_lambda = true;
                    break;
                } else {
                    // Neither comma, ), nor ->, not a lambda
                    break;
                }
            }
        }

        // Restore position
        self.current = checkpoint;

        is_lambda
    }

}

#[cfg(test)]
mod tests {
    use zymbol_lexer::Lexer;
    use zymbol_span::FileId;
    use zymbol_ast::Statement;
    use crate::Parser;

    fn parse(src: &str) -> Vec<Statement> {
        let (tokens, lex_diags) = Lexer::new(src, FileId(0)).tokenize();
        assert!(lex_diags.is_empty(), "lex errors: {:?}", lex_diags);
        let parser = Parser::new(tokens);
        let program = parser.parse().expect("parse error");
        program.statements
    }

    #[test]
    fn parse_set_numeral_mode_ascii() {
        let stmts = parse("#09#");
        assert_eq!(stmts.len(), 1);
        match &stmts[0] {
            Statement::SetNumeralMode { base, .. } => assert_eq!(*base, 0x0030),
            other => panic!("expected SetNumeralMode, got {:?}", other),
        }
    }

    #[test]
    fn parse_set_numeral_mode_devanagari() {
        let stmts = parse("#०९#");
        assert_eq!(stmts.len(), 1);
        match &stmts[0] {
            Statement::SetNumeralMode { base, .. } => assert_eq!(*base, 0x0966),
            other => panic!("expected SetNumeralMode, got {:?}", other),
        }
    }

    #[test]
    fn parse_set_numeral_mode_thai() {
        let stmts = parse("#๐๙#");
        assert_eq!(stmts.len(), 1);
        match &stmts[0] {
            Statement::SetNumeralMode { base, .. } => assert_eq!(*base, 0x0E50),
            other => panic!("expected SetNumeralMode, got {:?}", other),
        }
    }

    #[test]
    fn parse_mode_switch_followed_by_output() {
        // Mode switch + output statement both parse cleanly in sequence
        let stmts = parse("#09#\n>> 42 ¶");
        assert_eq!(stmts.len(), 3); // SetNumeralMode + Output + Newline
        assert!(matches!(stmts[0], Statement::SetNumeralMode { base: 0x0030, .. }));
        assert!(matches!(stmts[1], Statement::Output(_)));
    }

    /// BUG-ZYE-009: `..` binds looser than arithmetic. Each end and the step of
    /// a range is a whole addition, so `@ i:a + 1..b - 1:c * 2` is one range
    /// whose three parts are binary expressions, not `a + (1..b) - …`.
    #[test]
    fn range_ends_and_step_are_additions() {
        use zymbol_ast::Expr;
        use zymbol_common::BinaryOp;
        let stmts = parse("@ i:a + 1..b - 1:c * 2 { }");
        let Statement::Loop(l) = &stmts[0] else { panic!("expected a loop, got {:?}", stmts[0]) };
        let Some(iterable) = l.iterable.as_deref() else { panic!("expected a for-each loop") };
        let Expr::Range(r) = iterable else { panic!("expected a range, got {:?}", iterable) };
        assert!(matches!(&*r.start, Expr::Binary(b) if b.op == BinaryOp::Add));
        assert!(matches!(&*r.end, Expr::Binary(b) if b.op == BinaryOp::Sub));
        assert!(matches!(r.step.as_deref(), Some(Expr::Binary(b)) if b.op == BinaryOp::Mul));
    }

    /// And tighter than comparison: `a < 1..3` is a comparison against a
    /// range, which is refused later, not a range that starts at `a < 1`.
    #[test]
    fn range_binds_tighter_than_comparison() {
        use zymbol_ast::Expr;
        let stmts = parse("x = a < 1..3");
        let Statement::Assignment(asg) = &stmts[0] else { panic!("expected an assignment") };
        let Expr::Binary(b) = &asg.value else { panic!("expected a comparison, got {:?}", asg.value) };
        assert!(matches!(&*b.right, Expr::Range(_)));
    }

    #[test]
    fn a_loose_range_in_output_names_the_mistake() {
        // `>> 1..3`: the `1` is an item, and the `..` reaches the primary parser.
        let (tokens, _) = Lexer::new(">> 1..3 ¶", FileId(0)).tokenize();
        let errors = Parser::new(tokens).parse().expect_err("a range is not a value");
        assert_eq!(errors[0].message, "ranges can only be used in for-each loops");
    }
}

/// The variable an editing `$` writes to, when the whole expression is one such
/// edit and its receiver is a plain name.
///
/// This is what decides whether a statement modifies in place (decision 12).
/// Only the **editing** half of the family qualifies — `$+`, `$++`, `$~`, `$-`,
/// `$--`, `$-[…]`, `$+[…]`, `$^`, `$^+`, `$^-`. The consulting half (`$#`, `$?`,
/// `$[..]`, `$>`, `$|`, `$<`, …) never modifies anything, so discarding its
/// result is dead code and belongs to decision 19, not here.
///
/// Returning `None` for a receiver that is not a name is decision 20: `f()[1]$~ 5`
/// would modify a temporary nobody holds, so it is refused (see
/// `refuse_unanchored_edit`) rather than silently doing nothing.
///
/// The receiver must be a name plus **exactly one** access — `d[k]`, `d.k`, or
/// the deep form `d[i>j]`. It used to recurse, and that was the whole of a
/// silent data-destruction bug: `d["x"]["y"]$~ 9` found the base name `d` and
/// desugared to `d = d["x"]["y"]$~ 9`. The expression returns the RECEIVER it
/// updated — the inner dictionary — so `d` was replaced by its own child and
/// every other key vanished. Exit 0, no diagnostic, and all three engines
/// agreed, so no consensus run could see it.
///
/// Assigning the result back is only sound when the receiver IS the name, which
/// is what "exactly one access" means. Deeper writes have one form, `d[i>j]$~`,
/// and that is the decision recorded for `m[i][j] = v`: it breaks navigation
/// and intent.
/// What a statement-level `$` edit writes into.
///
/// Decision 12, the rule of the result: an edit whose result is the whole
/// statement modifies in place. That is done by desugaring to
/// `name = <the same expression>`, which is only sound when the thing the
/// expression RETURNS is what `name` should hold.
///
/// It returns the receiver it edited. So when the receiver is the name itself
/// (`arr$+ 3`) the desugaring is exact, and when the receiver is somewhere
/// *inside* the name (`d.x$+ 3`, `d.x["y"]$~ 5`) it is not: assigning the inner
/// collection to the outer name replaces the whole thing. That was a silent
/// data-destruction bug — `d["x"]["y"]$~ 9` left `d` holding `(y: 9)` with
/// every other key gone, exit 0, no diagnostic, all three engines agreeing.
///
/// So a receiver with a path is rewritten into a deep write at that path, which
/// is machinery all three engines already have.
enum EditAnchor {
    /// Not an editing `$` at all — the consulting half never modifies anything,
    /// so discarding its result is dead code (decision 19), not this.
    NotAnEdit,
    /// The receiver IS the name: `arr$+ 3`, `arr[i]$~ v`, `d.k$~ v`.
    Whole(EditRoot),
    /// The receiver is inside the name, at this path: `d.x$+ 3`, `d.x["y"]$~ 5`.
    Path(EditRoot, Vec<Box<Expr>>),
    /// An edit with nowhere to write, and why.
    Unanchored(&'static str),
}

/// The name an edit writes back to, with the anchoring it was written with.
///
/// `°` is not decoration on the receiver: it says which scope the name lives
/// in. The desugaring assigns to that name, so it has to assign with the same
/// anchoring or `x°[1]$~ 5` would write somewhere else than `x°` reads.
struct EditRoot {
    name: String,
    hot: bool,
    pre_hot: bool,
}

// A write reaches one place. A bracket with a range in it — `a[1..2]`,
// `m[1..2>1]` — selects several, and the parser builds a `FlatExtract` for it,
// so this help was unreachable until GLB-077 routed those receivers here.
// (`CHAINED_BRACKETS`, its neighbour, was deleted the same day: a bracket after a
// bracket is refused when it is READ, GLB-072, before any edit can see it.)
const RANGE_IN_PATH: &str = "a write reaches one place, so its path has no ranges";
const NO_NAME: &str = "this edits what the expression produced, and nothing holds it — assign the result to a name first";

/// The receiver of an editing `$`, or `None` when the expression is not one.
fn edit_receiver(expr: &Expr) -> Option<&Expr> {
    Some(match expr.unwrap_group() {
        Expr::CollectionAppend(x) => &x.collection,
        Expr::CollectionInsert(x) => &x.collection,
        Expr::CollectionRemoveValue(x) => &x.collection,
        Expr::CollectionRemoveAll(x) => &x.collection,
        Expr::CollectionRemoveAt(x) => &x.collection,
        Expr::CollectionRemoveRange(x) => &x.collection,
        Expr::CollectionSortAsc(x)
        | Expr::CollectionSortDesc(x)
        | Expr::CollectionSortCustom(x) => &x.collection,
        Expr::CollectionUpdate(x) => &x.target,
        Expr::ConcatBuild(x) => &x.base,
        _ => return None,
    })
}

/// Walks a receiver chain to its root, collecting one step per access.
///
/// A bracket directly after a bracket is refused: `d["x"]["y"]` is the deep
/// navigator spelled twice, and `d["x">"y"]` is the form. The dot composes
/// freely — it is a different syntax, not a second spelling of the same one —
/// so `d.x["y"]`, `d["x"].y` and `d.x.y` all name a place.
fn flatten_receiver(e: &Expr) -> Result<(EditRoot, Vec<Box<Expr>>), &'static str> {
    fn go(e: &Expr, out: &mut Vec<Box<Expr>>) -> Result<EditRoot, &'static str> {
        match e.unwrap_group() {
            Expr::Identifier(i) => Ok(EditRoot {
                name: i.name.clone(),
                hot: i.hot,
                pre_hot: i.pre_hot,
            }),
            Expr::Index(ix) => {
                let root = go(&ix.array, out)?;
                out.push(ix.index.clone());
                Ok(root)
            }
            Expr::DeepIndex(di) => {
                let root = go(&di.array, out)?;
                for step in &di.path.steps {
                    if step.range_end.is_some() {
                        return Err(RANGE_IN_PATH);
                    }
                    out.push(step.index.clone());
                }
                Ok(root)
            }
            e if is_ranged_path(e) => Err(RANGE_IN_PATH),
            // `d.k` is the same access as `d["k"]`, so it becomes the same step.
            Expr::MemberAccess(ma) if !ma.is_module_access => {
                let root = go(&ma.object, out)?;
                out.push(Box::new(Expr::Literal(LiteralExpr::new(
                    Literal::String(ma.field.clone()),
                    ma.span,
                ))));
                Ok(root)
            }
            _ => Err(NO_NAME),
        }
    }
    let mut steps = Vec::new();
    let root = go(e, &mut steps)?;
    Ok((root, steps))
}

/// `a[1..2]` or `m[1..2>1]`: one bracket whose path has a range in it, which
/// selects several places (GLB-077).
pub(crate) fn is_ranged_path(e: &Expr) -> bool {
    match e.unwrap_group() {
        Expr::FlatExtract(fe) => {
            !fe.double_bracket
                && fe.paths.len() == 1
                && fe.paths[0].steps.iter().any(|s| s.range_end.is_some())
        }
        _ => false,
    }
}

fn classify_edit(expr: &Expr) -> EditAnchor {
    let Some(receiver) = edit_receiver(expr) else {
        return EditAnchor::NotAnEdit;
    };
    let (root, steps) = match flatten_receiver(receiver) {
        Ok(v) => v,
        Err(why) => return EditAnchor::Unanchored(why),
    };
    // `$~` carries the final access inside its own target, so one step means the
    // receiver is the name. Every other edit takes the collection whole, so any
    // step at all puts the receiver inside the name.
    let carries_its_index = matches!(expr.unwrap_group(), Expr::CollectionUpdate(_));
    let exact = if carries_its_index { steps.len() <= 1 } else { steps.is_empty() };
    if exact {
        EditAnchor::Whole(root)
    } else {
        EditAnchor::Path(root, steps)
    }
}

/// Rewrites an edit whose receiver lives inside `root` into a deep write there.
///
/// `d.x["y"]$~ 5` becomes `d = d[<x>><y>]$~ 5` — the update moves onto the whole
/// path. Any other edit keeps its own shape and is placed back at its path:
/// `d.x$+ 3` becomes `d = d[<x>]$~ (d.x$+ 3)`, so the append still happens on
/// `d.x` and what lands in `d` is `d` with that key replaced.
fn rewrite_edit_at_path(
    expr: Expr,
    root: &EditRoot,
    steps: Vec<Box<Expr>>,
    span: zymbol_span::Span,
) -> Expr {
    let root_expr = Expr::Identifier(IdentifierExpr {
        name: root.name.clone(),
        span,
        hot: root.hot,
        pre_hot: root.pre_hot,
    });
    let path = NavPath {
        steps: steps
            .into_iter()
            .map(|index| NavStep { index, range_end: None })
            .collect(),
    };
    let place = Expr::DeepIndex(DeepIndexExpr {
        array: Box::new(root_expr),
        path,
        span,
    });
    let value = match expr {
        Expr::CollectionUpdate(cu) => *cu.value,
        other => other,
    };
    Expr::CollectionUpdate(CollectionUpdateExpr::new(
        Box::new(place),
        Box::new(value),
        span,
    ))
}

