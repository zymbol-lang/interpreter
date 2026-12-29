//! Variable and constant parsing for Zymbol-Lang
//!
//! Handles parsing of:
//! - Assignment: name = expr
//! - Constants: name := expr (immutable)
//! - Compound assignment: +=, -=, *=, /=, %=, ^=
//! - Increment/decrement: ++, --
//! - Lifetime end: \variable (explicit destruction)

use zymbol_ast::{Assignment, AssignSugar, HotAnchor, BinaryExpr, ConstDecl, DestructureAssign, DestructureItem, DestructurePattern, ErrorPropagateExpr, Expr, ExprStatement, IdentifierExpr, LifetimeEnd, LiteralExpr, Statement};
use zymbol_common::{BinaryOp, Literal};
use zymbol_error::Diagnostic;
use zymbol_lexer::TokenKind;
use crate::Parser;

impl Parser {
    /// Parse assignment statement: name = expr (with compound ops and increment/decrement)
    pub(crate) fn parse_assignment(&mut self) -> Result<Statement, Diagnostic> {
        let ident_token = self.advance();
        let (name, hot, pre_hot) = match &ident_token.kind {
            TokenKind::Ident(s)       => (s.clone(), false, false),
            TokenKind::HotIdent(s)    => (s.clone(), true,  false),
            TokenKind::PreHotIdent(s) => (s.clone(), false, true),
            _ => return Err(Diagnostic::error("expected identifier").with_span(ident_token.span)),
        };

        // `name[…]` at statement head — the withdrawn indexed assignment.
        //
        // The whole branch is a refusal now. `is_indexed_assignment` is the only
        // route into it and it answers true only when an assignment operator
        // follows the bracket group, so every shape that arrives here is the
        // form decision 6 withdrew. What replaced it, `arr[i]$~ value`, is an
        // expression and is parsed as one, by `parse_expr_or_edit_statement` —
        // the desugaring that used to sit below this used to serve `arr[i] = v`
        // and went out with the form.
        //
        // It outlived the form by one message: the fall-through here still said
        // "expected '=' after index expression for indexed assignment" and
        // helped with `syntax: arr[i] = val`, the very form refused two lines
        // above. Only `x°[` could still reach it, because the hot name skipped
        // the gate — and it reached it for `x°[1]$~ 5` and for the bare read
        // `x°[1]`, both of which are now parsed as what they are (GLB-027).
        if matches!(self.peek().kind, TokenKind::LBracket) {
            self.advance(); // consume '['
            // Read the index and its ']' so the refusal can point past them and
            // so a chained bracket is seen as one.
            let index_expr = self.parse_expr()?;
            let rbracket = self.peek().clone();
            if !matches!(rbracket.kind, TokenKind::RBracket) {
                // One text per failure: a bracket opened for an index and never
                // closed is the same failure here as in any expression, so it
                // gets the same words. This site had its own — "expected ']'
                // after index expression", with no help — and `x[1 2] = 5` is
                // what still reaches it. Which of the two helps is
                // `is_nav_index`'s choice in `parse_output_item_postfix`; here
                // the index has already been parsed, and a `>` in it is the
                // same answer.
                let navigating = matches!(
                    index_expr.unwrap_group(),
                    Expr::Binary(b) if b.op == BinaryOp::Gt
                );
                return Err(Diagnostic::error("expected ']' after index")
                    .with_span(rbracket.span)
                    .with_help(if navigating {
                        "array indexing must use brackets: arr[index] or arr[i>j]"
                    } else {
                        "array indexing must use brackets: arr[index]"
                    }));
            }
            self.advance(); // consume ']'

            // `m[1][2] = 77` — chained brackets. The indexed assignment does not
            // exist at any depth (decision 6), and nesting is navigated with
            // `>`: `m[1>2]`. Both halves belong in the message, because a reader
            // who wrote this needs to know the notation as well as the rule.
            if matches!(self.peek().kind, TokenKind::LBracket) {
                let span = ident_token.span.to(&self.peek().span);
                // Recovery belongs to the loop that catches this — see
                // `skip_statement` and GLB-007. Skipping here too ran it twice
                // and the second run took the block's closing brace.
                return Err(Diagnostic::error(format!(
                    "indexed assignment does not exist: '{}[…] =' is not a form of Zymbol",
                    name
                ))
                .with_span(span)
                .with_help(format!(
                    "nesting is navigated with '>', so this is '{}[i>j]$~ value' — '=' gives a value to a NAME, '$~' changes part of a collection",
                    name
                )));
            }

            // Decision 6 of Divergente_ES/forma/README.md: the indexed
            // assignment is withdrawn, in all three collections.
            //
            // `=` means "this NAME now holds this value", and `u["k"] = v` names
            // nothing: it reaches inside a structure and changes a part. Two
            // different operations under one sign. Modifying is `$~`, which says
            // so — and it is the same rule for the array, the dictionary and
            // (as a refusal) the positional tuple.
            //
            // This could not be withdrawn until `u["k"]$~ v` worked as a
            // statement, which is decision 12 and landed first: prohibiting the
            // old form while the new one did not parse would have left the
            // language with no way at all to change an element.
            let assign_tok = self.peek().clone();
            return Err(Diagnostic::error(format!(
                "indexed assignment does not exist: '{}[…] =' is not a form of Zymbol",
                name
            ))
            .with_span(ident_token.span.to(&assign_tok.span))
            .with_help(format!(
                "use '{}[i]$~ value' to modify in place — '=' gives a value to a NAME, '$~' changes part of a collection",
                name
            )));
        }

        let assign_token = self.peek();

        // Check for error propagation as statement: value$!!
        if matches!(assign_token.kind, TokenKind::DollarExclaimExclaim) {
            let op_token = self.advance(); // consume $!!
            let ident_expr = Expr::Identifier(IdentifierExpr::new(name.clone(), ident_token.span));
            let span = ident_token.span.to(&op_token.span);
            let propagate_expr = Expr::ErrorPropagate(ErrorPropagateExpr::new(Box::new(ident_expr), span));
            return Ok(Statement::Expr(ExprStatement::new(propagate_expr, span)));
        }

        // Check for increment/decrement (++, --)
        if matches!(assign_token.kind, TokenKind::PlusPlus | TokenKind::MinusMinus) {
            let op_token = self.advance();
            let op = match op_token.kind {
                TokenKind::PlusPlus => BinaryOp::Add,
                TokenKind::MinusMinus => BinaryOp::Sub,
                _ => unreachable!(),
            };

            // Expand x++ to x = x + 1 (or x-- to x = x - 1)
            let var_expr = Expr::Identifier(IdentifierExpr::new(name.clone(), ident_token.span));
            let one_expr = Expr::Literal(LiteralExpr::new(Literal::Int(1), op_token.span));

            let binary_expr = Expr::Binary(BinaryExpr::new(
                op,
                Box::new(var_expr),
                Box::new(one_expr),
                ident_token.span.to(&op_token.span),
            ));

            let span = ident_token.span.to(&op_token.span);
            let sugar = if matches!(op_token.kind, TokenKind::PlusPlus) {
                AssignSugar::Increment
            } else {
                AssignSugar::Decrement
            };
            return Ok(Statement::Assignment(Assignment { name, value: binary_expr, span, hot, pre_hot, anchor: HotAnchor::of(hot, pre_hot), sugar, written: None }));
        }

        // Check for compound assignment (+=, -=, *=, /=, %=, ^=)
        let op = match assign_token.kind {
            TokenKind::PlusAssign => Some(BinaryOp::Add),
            TokenKind::MinusAssign => Some(BinaryOp::Sub),
            TokenKind::StarAssign => Some(BinaryOp::Mul),
            TokenKind::SlashAssign => Some(BinaryOp::Div),
            TokenKind::SlashBangAssign => Some(BinaryOp::IntDiv),
            TokenKind::PercentAssign => Some(BinaryOp::Mod),
            TokenKind::CaretAssign => Some(BinaryOp::Pow),
            TokenKind::Assign => None, // Regular assignment
            _ => {
                return Err(Diagnostic::error("expected assignment operator (=, +=, -=, *=, /=, /!=, %=, ^=, ++, --)")
                    .with_span(assign_token.span)
                    .with_help("use '=' to assign a value to a variable"));
            }
        };

        self.advance(); // consume assignment operator
        let marked = self.marked.len();

        if let Some(op) = op {
            // Compound assignment: expand a += b to a = a + b
            let right_expr = self.parse_expr()?;

            let var_expr = Expr::Identifier(IdentifierExpr::new(name.clone(), ident_token.span));
            let binary_expr = Expr::Binary(BinaryExpr::new(
                op,
                Box::new(var_expr),
                Box::new(right_expr.clone()),
                ident_token.span.to(&right_expr.span()),
            ));

            let span = ident_token.span.to(&binary_expr.span());
            Ok(Statement::Assignment(Assignment {
                name,
                value: binary_expr,
                span,
                hot,
                pre_hot,
                anchor: HotAnchor::of(hot, pre_hot),
                sugar: AssignSugar::Compound(op),
                written: None,
            }))
        } else {
            // Regular assignment: name = expr [expr ...]
            // Juxtaposition concatenation: s = "hello" ' ' name " world"
            // Same-line adjacent primaries are implicitly concatenated (no separator needed)
            let first = self.parse_expr()?;
            let value = self.parse_juxtapose_chain(first)?;
            let span = ident_token.span.to(&value.span());
            let anchor = HotAnchor::of(hot, pre_hot).or_else(|| {
                self.marked[marked..].iter().find(|(n, _)| *n == name).map(|&(_, a)| a)
            });
            self.marked.truncate(marked);
            Ok(Statement::Assignment(Assignment { name, value, span, hot, pre_hot, anchor, sugar: AssignSugar::None, written: None }))
        }
    }

    /// Parse constant declaration: name := expr
    pub(crate) fn parse_const_decl(&mut self) -> Result<Statement, Diagnostic> {
        let ident_token = self.advance();
        let name = match &ident_token.kind {
            TokenKind::Ident(s) => s.clone(),
            _ => return Err(Diagnostic::error("expected identifier").with_span(ident_token.span)),
        };

        // Expect :=
        let const_assign_token = self.peek();
        if !matches!(const_assign_token.kind, TokenKind::ConstAssign) {
            return Err(Diagnostic::error("expected := for constant declaration")
                .with_span(const_assign_token.span)
                .with_help("use := to declare constants (immutable values)"));
        }

        self.advance(); // consume :=

        // Parse value expression with juxtaposition concatenation: NAME := "hello" ' ' name
        let first = self.parse_expr()?;
        let value = self.parse_juxtapose_chain(first)?;
        let span = ident_token.span.to(&value.span());

        Ok(Statement::ConstDecl(ConstDecl::new(name, value, span)))
    }

    /// Build a juxtaposition-concatenation chain from an initial expression.
    /// Same-line adjacent primaries are treated as implicit string concatenation:
    ///   s = "hello" ' ' name " world"
    /// The comma operator is no longer used for concat — use juxtaposition or + for strings.
    pub(crate) fn parse_juxtapose_chain(&mut self, first: Expr) -> Result<Expr, Diagnostic> {
        self.parse_juxtapose_chain_inner(first, true)
    }

    /// Parse an expression in a delimited position — a call argument, an array
    /// element, a tuple element or a grouped expression — allowing implicit
    /// concatenation there too:
    ///   panel(" " label(k) value)      [a " " b]      (a " " b)
    ///
    /// Juxtaposition used to exist only at statement level, so any composed
    /// string handed to a function needed an intermediate variable first.
    ///
    /// A following `(` never juxtaposes here, unlike at statement level: inside
    /// an argument list a parenthesis is ambiguous with a lambda, a tuple and a
    /// grouped expression, and reading it as concatenation would silently
    /// reinterpret those.
    pub(crate) fn parse_expr_juxt(&mut self) -> Result<Expr, Diagnostic> {
        let first = self.parse_expr()?;
        self.parse_juxtapose_chain_inner(first, false)
    }

    fn parse_juxtapose_chain_inner(
        &mut self,
        first: Expr,
        allow_lparen: bool,
    ) -> Result<Expr, Diagnostic> {
        let mut acc = first;
        loop {
            let next_tok = self.peek();
            let same_line = next_tok.span.start.line == acc.span().end.line;
            let can_juxt = (Self::can_juxtapose(&next_tok.kind)
                || (matches!(next_tok.kind, TokenKind::Pipe) && self.pipe_opens()))
                || (allow_lparen
                    && matches!(next_tok.kind, TokenKind::LParen)
                    && matches!(acc.unwrap_group(), Expr::Literal(_) | Expr::Binary(_)));
            if same_line && can_juxt {
                let next_expr = self.parse_expr()?;
                let span = acc.span().to(&next_expr.span());
                acc = Expr::Binary(BinaryExpr::new(
                    BinaryOp::Concat,
                    Box::new(acc),
                    Box::new(next_expr),
                    span,
                ));
            } else {
                break;
            }
        }
        Ok(acc)
    }

    /// Returns true if this token kind can start a juxtaposed expression.
    /// Used to detect implicit concatenation: s = "hello" ' ' name " world"
    /// Note: LParen is intentionally excluded — it is ambiguous with lambda
    /// comparators (e.g. arr$^+ (a, b -> ...)) and grouped expressions.
    ///
    /// A prefix operator starts an operand too, as it does after `>>` in every
    /// engine (GLB-114, decided 2026-10-09): the casts, the `#…|x|` formats,
    /// `0x|x|` and its siblings, and `!`. None of them can be read any other way
    /// after a complete expression on the same line, and listing only literals
    /// and names refused `x = "a" ###n`, `<~ "a" #|s|` and `s$++ "b" !ok`, which
    /// the browser engine and `>> "a" ###n ¶` take.
    pub(crate) fn can_juxtapose(kind: &TokenKind) -> bool {
        matches!(kind,
            TokenKind::String(_) |
            TokenKind::StringInterpolated(_) |
            TokenKind::Char(_) |
            TokenKind::Integer(_) |
            TokenKind::Float(_) |
            TokenKind::Boolean(_) |
            TokenKind::Ident(_) |
            TokenKind::HotIdent(_) |
            TokenKind::HashHashDot |
            TokenKind::HashHashHash |
            TokenKind::HashHashBang |
            TokenKind::HashHashApos |
            TokenKind::HashPipe |
            TokenKind::HashDot |
            TokenKind::HashExclaim |
            TokenKind::HashComma |
            TokenKind::HashCaret |
            TokenKind::BaseBinary |
            TokenKind::BaseOctal |
            TokenKind::BaseDecimal |
            TokenKind::BaseHex |
            TokenKind::Not
        )
    }

    /// Returns true if current `[` starts a destructure assignment (not an array literal).
    /// Uses save/restore to look past the bracket group and check for `=`.
    pub(crate) fn is_array_destructure(&mut self) -> bool {
        let saved = self.current;
        self.advance(); // consume [
        let mut depth = 1i32;
        while depth > 0 && !self.is_at_end() {
            match self.peek().kind {
                TokenKind::LBracket => { depth += 1; self.advance(); }
                TokenKind::RBracket => { depth -= 1; self.advance(); }
                _ => { self.advance(); }
            }
        }
        let result = matches!(self.peek().kind, TokenKind::Assign);
        self.current = saved;
        result
    }

    /// Returns true if current `(` starts a destructure assignment (not a tuple expression).
    /// Uses save/restore to look past the paren group and check for `=`.
    pub(crate) fn is_tuple_destructure(&mut self) -> bool {
        let saved = self.current;
        self.advance(); // consume `(` or `#(`
        let mut depth = 1i32;
        while depth > 0 && !self.is_at_end() {
            match self.peek().kind {
                // `#(` opens as surely as `(` does, and a dictionary literal
                // nested inside the pattern's right-hand side must not close
                // it early.
                TokenKind::LParen | TokenKind::HashLParen => { depth += 1; self.advance(); }
                TokenKind::RParen => { depth -= 1; self.advance(); }
                _ => { self.advance(); }
            }
        }
        let result = matches!(self.peek().kind, TokenKind::Assign);
        self.current = saved;
        result
    }

    /// Parse a destructure assignment: `[a, b] = expr` or `(name: n, age: a) = expr`
    pub(crate) fn parse_destructure_assign(&mut self) -> Result<Statement, Diagnostic> {
        let start_span = self.peek().span;

        let pattern = if matches!(self.peek().kind, TokenKind::LBracket) {
            self.parse_array_destructure_pattern()?
        } else {
            self.parse_tuple_destructure_pattern()?
        };

        let assign_tok = self.peek().clone();
        if !matches!(assign_tok.kind, TokenKind::Assign) {
            return Err(Diagnostic::error("expected '=' in destructure assignment")
                .with_span(assign_tok.span));
        }
        self.advance(); // consume =

        let value = self.parse_expr()?;
        let span = start_span.to(&value.span());
        Ok(Statement::DestructureAssign(DestructureAssign::new(pattern, value, span)))
    }

    pub(crate) fn parse_array_destructure_pattern(&mut self) -> Result<DestructurePattern, Diagnostic> {
        // (see `reject_second_rest` at the bottom of this file)
        self.advance(); // consume [
        let mut items = Vec::new();
        // A comma follows an item: `[, b]` and `[a,, b]` are not patterns, and
        // to skip a position is written `_`. They were read as `[b]` and
        // `[a, b]` (GLB-193).
        let mut commas = 0;
        loop {
            match self.peek().kind.clone() {
                TokenKind::RBracket => { self.advance(); break; }
                TokenKind::Comma if commas < items.len() => { self.advance(); commas = items.len(); }
                TokenKind::Star => {
                    let star_span = self.peek().span;
                    self.advance(); // consume *
                    let ident = self.peek().clone();
                    let name = match &ident.kind {
                        TokenKind::Ident(n) => n.clone(),
                        _ => return Err(Diagnostic::error("expected identifier after '*' in destructure")
                            .with_span(ident.span)),
                    };
                    self.advance();
                    if let Some(d) = reject_second_rest(&items, star_span) {
                        return Err(d);
                    }
                    items.push(DestructureItem::Rest(name));
                }
                TokenKind::Underscore => {
                    self.advance();
                    items.push(DestructureItem::Ignore);
                }
                TokenKind::Ident(n) => {
                    let name = n.clone();
                    self.advance();
                    items.push(DestructureItem::Bind(name));
                }
                _ => return Err(Diagnostic::error("expected identifier, '*rest', or '_' in array destructure")
                    .with_span(self.peek().span)),
            }
        }
        Ok(DestructurePattern::Array(items))
    }

    pub(crate) fn parse_tuple_destructure_pattern(&mut self) -> Result<DestructurePattern, Diagnostic> {
        let opener = self.advance(); // consume `(` or `#(`

        // Determine named vs positional: if first content is `ident :` → named
        let is_named = matches!(
            (self.peek().kind.clone(), self.peek_ahead(1).map(|t| t.kind.clone())),
            (TokenKind::Ident(_), Some(TokenKind::Colon))
        );

        // A dictionary pattern is written `#(…)`, as the literal is (GLB-122).
        // The bare `(name: n) = d` kept running after the literal `(a: 1)` was
        // refused in v0.0.9 — the second spelling the mark was introduced to
        // end, on the one side of `=` nobody had looked at.
        if is_named && matches!(opener.kind, TokenKind::LParen) {
            return Err(Diagnostic::error("a dictionary pattern is written `#(…)`")
                .with_span(opener.span)
                .with_help(
                    "write `#(` here: `#(name: n) = d`. A bare `(…)` takes a \
                     tuple apart, by position",
                ));
        }

        // And the other half (GLB-123): `#(` says "dictionary", so what is
        // inside is `key: name` pairs. `#(a, b) = (1, 2)` took a TUPLE apart
        // by position under the dictionary's mark, in the two Rust engines
        // only — a second spelling of `(a, b)`, on the same side of `=`.
        if !is_named && matches!(opener.kind, TokenKind::HashLParen) {
            return Err(Diagnostic::error("a dictionary pattern takes `key: name` pairs")
                .with_span(opener.span)
                .with_help(
                    "`#(name: n) = d` unpacks a dictionary; write `(a, b) = t` \
                     to take a tuple apart, by position",
                ));
        }

        let mut named_pairs: Vec<(String, String)> = Vec::new();
        let mut positional_items: Vec<DestructureItem> = Vec::new();

        // As in an array pattern: a comma follows an item (GLB-193).
        let mut commas = 0;
        loop {
            let read = named_pairs.len() + positional_items.len();
            match self.peek().kind.clone() {
                TokenKind::RParen => { self.advance(); break; }
                TokenKind::Comma if commas < read => { self.advance(); commas = read; }
                TokenKind::Star if !is_named => {
                    let star_span = self.peek().span;
                    self.advance();
                    let ident = self.peek().clone();
                    let name = match &ident.kind {
                        TokenKind::Ident(n) => n.clone(),
                        _ => return Err(Diagnostic::error("expected identifier after '*' in destructure")
                            .with_span(ident.span)),
                    };
                    self.advance();
                    if let Some(d) = reject_second_rest(&positional_items, star_span) {
                        return Err(d);
                    }
                    positional_items.push(DestructureItem::Rest(name));
                }
                TokenKind::Ident(n) if is_named => {
                    let field = n.clone();
                    self.advance(); // consume field name
                    // Expect ':'
                    let colon = self.peek().clone();
                    if !matches!(colon.kind, TokenKind::Colon) {
                        return Err(Diagnostic::error("expected ':' after field name in named tuple destructure")
                            .with_span(colon.span));
                    }
                    self.advance(); // consume :
                    let var_tok = self.peek().clone();
                    let var_name = match &var_tok.kind {
                        TokenKind::Ident(n) => n.clone(),
                        _ => return Err(Diagnostic::error("expected variable name after ':' in named tuple destructure")
                            .with_span(var_tok.span)),
                    };
                    self.advance();
                    named_pairs.push((field, var_name));
                }
                TokenKind::Ident(n) if !is_named => {
                    let name = n.clone();
                    self.advance();
                    positional_items.push(DestructureItem::Bind(name));
                }
                // `_` discards a position — decision 23. It already worked in
                // the ARRAY pattern (`[a, _, c]`) and was an error here, which
                // is an inconsistency between two patterns that say the same
                // thing (DI-16). There was no mark to design: the job was to
                // accept in one pattern what the other already accepted.
                //
                // All three reference languages have it: `_, x = t` in Python,
                // `[, x]` in JS, `let (_, r)` in Swift.
                TokenKind::Underscore if !is_named => {
                    self.advance();
                    positional_items.push(DestructureItem::Ignore);
                }
                _ => return Err(Diagnostic::error("unexpected token in tuple destructure pattern")
                    .with_span(self.peek().span)),
            }
        }

        if is_named {
            Ok(DestructurePattern::NamedTuple(named_pairs))
        } else {
            Ok(DestructurePattern::Positional(positional_items))
        }
    }

    /// Parse lifetime end: \variable
    pub(crate) fn parse_lifetime_end(&mut self) -> Result<Statement, Diagnostic> {
        let backslash_token = self.advance(); // consume \

        // Expect identifier
        let ident_token = self.peek();
        if !matches!(ident_token.kind, TokenKind::Ident(_)) {
            return Err(Diagnostic::error("expected variable name after \\")
                .with_span(ident_token.span)
                .with_help("syntax: \\variable to explicitly destroy a variable"));
        }

        let ident_token = self.advance(); // consume identifier
        let variable_name = match &ident_token.kind {
            TokenKind::Ident(s) => s.clone(),
            _ => unreachable!(),
        };

        let span = backslash_token.span.to(&ident_token.span);
        Ok(Statement::LifetimeEnd(LifetimeEnd::new(variable_name, span)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zymbol_lexer::Lexer;
    use zymbol_span::FileId;
    use zymbol_ast::Program;

    fn parse(source: &str) -> Result<Program, Vec<Diagnostic>> {
        let lexer = Lexer::new(source, FileId(0));
        let (tokens, lex_diagnostics) = lexer.tokenize();

        if !lex_diagnostics.is_empty() {
            return Err(lex_diagnostics);
        }

        let parser = crate::Parser::new(tokens);
        parser.parse()
    }

    #[test]
    fn test_parse_assignment() {
        let program = parse("x = \"hello\"").expect("should parse");
        assert_eq!(program.statements.len(), 1);

        match &program.statements[0] {
            Statement::Assignment(assign) => {
                assert_eq!(assign.name, "x");
                match &assign.value {
                    Expr::Literal(lit) => match &lit.value {
                        Literal::String(s) => assert_eq!(s, "hello"),
                        _ => panic!("Expected string"),
                    },
                    _ => panic!("Expected literal"),
                }
            }
            _ => panic!("Expected assignment"),
        }
    }
}

/// Refuse a second `*rest` in one destructuring pattern.
///
/// Two rests are ambiguous by definition: nothing says where the first ends and
/// the second begins, and every engine invented a different split rather than
/// saying so. `[a, *r, *s, z] = [1,2,3,4,5]` gave three answers on the same
/// input — `r=[2,3,4] s=[5] z=##_` in the tree-walker, `r=[2,3] s=[3] z=5` in the
/// VM, which returns the 3 **twice**, and `r=[2,3] s=[4,5] z=##_` in the browser
/// engine. A result that repeats an element cannot be right under any reading of
/// what a rest is (DM-17, decision 26).
///
/// Python refuses the same form: `SyntaxError: multiple starred expressions in
/// assignment`. Refusing in the parser rather than at run time means `zymbol
/// check` catches it, which is where a pattern mistake should surface.
///
/// The legitimate single rest — `[a0, *aR, a9]`, `(t0, *tR, t9)` — is untouched
/// and worked identically in all three engines, which is why nobody noticed.
fn reject_second_rest(
    items: &[DestructureItem],
    star_span: zymbol_span::Span,
) -> Option<Diagnostic> {
    if items.iter().any(|i| matches!(i, DestructureItem::Rest(_))) {
        Some(
            Diagnostic::error("only one '*rest' is allowed in a destructure pattern")
                .with_span(star_span)
                .with_help("two rests cannot be told apart: nothing says where the first ends"),
        )
    } else {
        None
    }
}
