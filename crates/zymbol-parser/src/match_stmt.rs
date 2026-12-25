//! MATCH expression and pattern matching parsing for Zymbol-Lang
//!
//! Handles parsing of:
//! - MATCH expression: ?? expr { cases }
//! - MATCH statement: ?? expr { cases } (discards value)
//! - Pattern matching: literals, ranges, lists, comparison patterns, identifier, wildcard

use zymbol_ast::{Expr, LiteralExpr, MatchCase, MatchExpr, Pattern, Statement};
use zymbol_common::{BinaryOp, Literal};
use zymbol_error::Diagnostic;
use zymbol_lexer::TokenKind;
use zymbol_span::Span;
use crate::Parser;

impl Parser {
    /// Parse match expression: ?? expr { pattern => value }
    pub(crate) fn parse_match_expr(&mut self) -> Result<Expr, Diagnostic> {
        let match_expr = self.parse_match_expr_inner()?;
        Ok(Expr::Match(match_expr))
    }

    /// Parse match as a statement: ?? expr { cases } (discards return value)
    pub(crate) fn parse_match_statement(&mut self) -> Result<Statement, Diagnostic> {
        let match_expr = self.parse_match_expr_inner()?;
        Ok(Statement::Match(match_expr))
    }

    /// Parse match expression internals (common logic for both expression and statement forms)
    pub(crate) fn parse_match_expr_inner(&mut self) -> Result<MatchExpr, Diagnostic> {
        let start_token = self.advance(); // consume ??

        // Parse scrutinee expression
        let scrutinee = Box::new(self.parse_expr()?);

        // Expect {
        let lbrace_token = self.peek().clone();
        if !matches!(lbrace_token.kind, TokenKind::LBrace) {
            return Err(Diagnostic::error("expected '{' after match expression")
                .with_span(lbrace_token.span)
                .with_help("match syntax: ?? expr { pattern => value }"));
        }
        self.advance(); // consume {

        // Parse match cases
        let mut cases = Vec::new();

        while !matches!(self.peek().kind, TokenKind::RBrace) && !self.is_at_end() {
            let case_start = self.peek().span;

            // Parse pattern
            let pattern = self.parse_pattern()?;

            // Expect =>
            let arrow_token = self.peek().clone();
            if !matches!(arrow_token.kind, TokenKind::FatArrow) {
                return Err(Diagnostic::error("expected '=>' after pattern")
                    .with_span(arrow_token.span)
                    .with_help("match case syntax: pattern => [value] [{ block }]"));
            }
            self.advance(); // consume =>

            // Check if we have a block-only case (no value)
            let (value, block) = if matches!(self.peek().kind, TokenKind::LBrace) {
                // Block-only case: pattern : { block }
                let block = Some(self.parse_block()?);
                (None, block)
            } else {
                // Value case: pattern : value [ { block } ]
                // Use parse_match_arm_value to avoid consuming comparison operators
                // from the next arm's pattern (e.g. "ice" < 20 would be a false parse)
                let value = Some(self.parse_match_arm_value()?);
                let block = if matches!(self.peek().kind, TokenKind::LBrace) {
                    Some(self.parse_block()?)
                } else {
                    None
                };
                (value, block)
            };

            let case_end = if let Some(ref blk) = block {
                blk.span
            } else if let Some(ref val) = value {
                val.span()
            } else {
                // This shouldn't happen - we should have either value or block
                arrow_token.span
            };

            let case_span = case_start.to(&case_end);
            cases.push(MatchCase::new(pattern, value, block, case_span));
        }

        // Expect }
        let rbrace_token = self.peek().clone();
        if !matches!(rbrace_token.kind, TokenKind::RBrace) {
            return Err(Diagnostic::error("expected '}' to close match expression")
                .with_span(rbrace_token.span)
                .with_help("match expression must be enclosed in braces"));
        }
        self.advance(); // consume }

        let span = start_token.span.to(&rbrace_token.span);
        Ok(MatchExpr::new(scrutinee, cases, span))
    }

    /// Parse pattern for match expressions, including `||` alternatives.
    ///
    /// `p1 || p2 || p3` matches when any alternative matches. Alternatives are
    /// only recognised at the top level of an arm — inside a list pattern the
    /// elements are primary patterns, so `[1, 2]` stays unambiguous.
    pub(crate) fn parse_pattern(&mut self) -> Result<Pattern, Diagnostic> {
        let first = self.parse_pattern_primary()?;

        if !matches!(self.peek().kind, TokenKind::Or) {
            Self::refuse_error_in_list(&first)?;
            return Ok(first);
        }

        let start_span = first.span();
        let mut alternatives = vec![first];

        while matches!(self.peek().kind, TokenKind::Or) {
            self.advance(); // consume ||
            alternatives.push(self.parse_pattern_primary()?);
        }

        let end_span = alternatives
            .last()
            .expect("alternatives always contains the first pattern")
            .span();
        for alt in &alternatives {
            Self::refuse_error_in_list(alt)?;
            // A name bound in one alternative would not exist when another matched.
            if let Pattern::ErrorKind(_, Some(_), span) = alt {
                return Err(Diagnostic::error("a pattern that names an error's message stands alone in its arm")
                    .with_span(*span)
                    .with_help("give it an arm of its own, or match the kind without naming the message: ##Kind(_)"));
            }
        }
        Ok(Pattern::Or(alternatives, start_span.to(&end_span)))
    }

    /// An element of a list pattern is a value compared with an element of the
    /// array; an error pattern takes a value apart, and belongs to an arm.
    fn refuse_error_in_list(p: &Pattern) -> Result<(), Diagnostic> {
        let Pattern::List(items, _) = p else { return Ok(()) };
        for item in items {
            if let Pattern::ErrorKind(_, _, span) = item {
                return Err(Diagnostic::error("an error pattern is not an element of a list pattern")
                    .with_span(*span)
                    .with_help("match the error in an arm of its own: ##Kind(m) => …"));
            }
            Self::refuse_error_in_list(item)?;
        }
        Ok(())
    }

    /// Parse a single (non-alternative) pattern
    /// An integer pattern whose value is already read: `n`, or `n..m` when a
    /// `..` follows. Either end may carry a `-`.
    fn finish_int_pattern(&mut self, n: i64, start_span: Span) -> Result<Pattern, Diagnostic> {
        if !matches!(self.peek().kind, TokenKind::DotDot) {
            return Ok(Pattern::Literal(Literal::Int(n), start_span));
        }
        self.advance(); // consume ..
        let end_token = self.peek().clone();
        let (end_n, end_span) = match &end_token.kind {
            TokenKind::Integer(end_n) => {
                let end_n = *end_n;
                self.advance();
                (end_n, end_token.span)
            }
            TokenKind::Minus
                if matches!(self.peek_ahead(1).map(|t| &t.kind), Some(TokenKind::Integer(_))) =>
            {
                self.advance(); // consume -
                let num = self.advance();
                let TokenKind::Integer(end_n) = num.kind else { unreachable!() }; // guarded above
                (-end_n, end_token.span.to(&num.span))
            }
            _ => {
                return Err(Diagnostic::error("expected integer after '..' in range pattern")
                    .with_span(end_token.span));
            }
        };
        let span = start_span.to(&end_span);
        let start_expr = Box::new(Expr::Literal(LiteralExpr::new(Literal::Int(n), start_span)));
        let end_expr = Box::new(Expr::Literal(LiteralExpr::new(Literal::Int(end_n), end_span)));
        Ok(Pattern::Range(start_expr, end_expr, span))
    }

    fn parse_pattern_primary(&mut self) -> Result<Pattern, Diagnostic> {
        let token = self.peek().clone();

        let pattern = match &token.kind {
            // `##Kind`, `##Kind(_)`, `##Kind(name)` — an error of that kind
            // (GAP-GOL-016). Written together, as the constructor is.
            TokenKind::Hash
                if matches!(self.peek_ahead(1).map(|t| t.kind.clone()), Some(TokenKind::Hash))
                    && matches!(self.peek_ahead(2).map(|t| t.kind.clone()),
                                Some(TokenKind::Ident(_))) =>
            {
                let first = self.advance();
                let second = self.advance();
                let name_tok = self.advance();
                let TokenKind::Ident(kind) = name_tok.kind.clone() else { unreachable!() };
                if second.span.start.byte_offset != first.span.end.byte_offset
                    || name_tok.span.start.byte_offset != second.span.end.byte_offset
                {
                    return Err(Diagnostic::error(format!("an error kind is written together: ##{kind}"))
                        .with_span(first.span.to(&name_tok.span)));
                }
                let open = self.peek().clone();
                if !matches!(open.kind, TokenKind::LParen)
                    || open.span.start.byte_offset != name_tok.span.end.byte_offset
                {
                    return Ok(Pattern::ErrorKind(kind, None, first.span.to(&name_tok.span)));
                }
                self.advance(); // (
                let inner = self.advance();
                let binding = match &inner.kind {
                    TokenKind::Ident(n) => Some(n.clone()),
                    TokenKind::Underscore => None,
                    _ => {
                        return Err(Diagnostic::error(
                            "an error pattern names its message, or ignores it with _")
                            .with_span(inner.span)
                            .with_help(format!("##{kind}(message) binds it for the arm; ##{kind}(_) or ##{kind} matches the kind alone")));
                    }
                };
                let close = self.peek().clone();
                if !matches!(close.kind, TokenKind::RParen) {
                    return Err(Diagnostic::error("expected ')' to close the error pattern")
                        .with_span(close.span)
                        .with_help(format!("an error pattern is written ##{kind}(message)")));
                }
                self.advance();
                Pattern::ErrorKind(kind, binding, first.span.to(&close.span))
            }
            TokenKind::Underscore => {
                self.advance(); // consume _
                Pattern::Wildcard(token.span)
            }
            TokenKind::String(s) => {
                let s = s.clone();
                self.advance(); // consume string
                Pattern::Literal(Literal::String(s), token.span)
            }
            // A negative number is a literal like any other (GLB-062, decided
            // 2026-09-26): `-1 => …`, and in a range `-5..-1`. Only a sign
            // followed by a number: `-x` is still not a pattern.
            TokenKind::Minus
                if matches!(self.peek_ahead(1).map(|t| &t.kind),
                            Some(TokenKind::Integer(_)) | Some(TokenKind::Float(_))) =>
            {
                self.advance(); // consume -
                let num = self.advance();
                let span = token.span.to(&num.span);
                match num.kind {
                    TokenKind::Integer(n) => self.finish_int_pattern(-n, span)?,
                    TokenKind::Float(f) => Pattern::Literal(Literal::Float(-f), span),
                    _ => unreachable!(), // guarded by the match above
                }
            }
            TokenKind::Integer(n) => {
                let n = *n;
                self.advance(); // consume integer
                self.finish_int_pattern(n, token.span)?
            }
            TokenKind::Char(c) => {
                let c = *c;
                let start_span = token.span;
                self.advance(); // consume char

                // Check for range pattern: 'a'..'z'
                if matches!(self.peek().kind, TokenKind::DotDot) {
                    self.advance(); // consume ..

                    let end_token = self.peek().clone();
                    match &end_token.kind {
                        TokenKind::Char(end_c) => {
                            let end_c = *end_c;
                            self.advance(); // consume end char

                            let span = start_span.to(&end_token.span);
                            let start_expr = Box::new(Expr::Literal(LiteralExpr::new(
                                Literal::Char(c),
                                start_span,
                            )));
                            let end_expr = Box::new(Expr::Literal(LiteralExpr::new(
                                Literal::Char(end_c),
                                end_token.span,
                            )));
                            Pattern::Range(start_expr, end_expr, span)
                        }
                        _ => {
                            return Err(Diagnostic::error("expected char after '..' in range pattern")
                                .with_span(end_token.span));
                        }
                    }
                } else {
                    Pattern::Literal(Literal::Char(c), token.span)
                }
            }
            TokenKind::Float(f) => {
                let f = *f;
                self.advance(); // consume float
                Pattern::Literal(Literal::Float(f), token.span)
            }
            TokenKind::Boolean(b) => {
                let b = *b;
                self.advance(); // consume boolean
                Pattern::Literal(Literal::Bool(b), token.span)
            }
            TokenKind::LBracket => {
                // Parse list pattern: [pat1, pat2, ...]
                let start_token = self.advance(); // consume [
                let mut patterns = Vec::new();

                // Handle empty list []
                if matches!(self.peek().kind, TokenKind::RBracket) {
                    let end_token = self.advance(); // consume ]
                    let span = start_token.span.to(&end_token.span);
                    return Ok(Pattern::List(patterns, span));
                }

                // Parse first pattern
                patterns.push(self.parse_pattern_primary()?);

                // Parse remaining patterns (comma-separated)
                while matches!(self.peek().kind, TokenKind::Comma) {
                    self.advance(); // consume ,

                    // Allow trailing comma
                    if matches!(self.peek().kind, TokenKind::RBracket) {
                        break;
                    }

                    patterns.push(self.parse_pattern_primary()?);
                }

                // Expect ]
                let end_token = self.peek().clone();
                if !matches!(end_token.kind, TokenKind::RBracket) {
                    return Err(Diagnostic::error("expected ']' to close list pattern")
                        .with_span(end_token.span));
                }
                self.advance(); // consume ]

                let span = start_token.span.to(&end_token.span);
                Pattern::List(patterns, span)
            }
            // Comparison patterns: < 0, > 10, <= 5, >= 1, == x, <> x
            // Use parse_addition() to avoid consuming comparison operators from the next arm
            TokenKind::Lt => {
                self.advance(); // consume <
                let rhs = Box::new(self.parse_addition()?);
                let span = token.span.to(&rhs.span());
                Pattern::Comparison(BinaryOp::Lt, rhs, span)
            }
            TokenKind::Gt => {
                self.advance(); // consume >
                let rhs = Box::new(self.parse_addition()?);
                let span = token.span.to(&rhs.span());
                Pattern::Comparison(BinaryOp::Gt, rhs, span)
            }
            TokenKind::Le => {
                self.advance(); // consume <=
                let rhs = Box::new(self.parse_addition()?);
                let span = token.span.to(&rhs.span());
                Pattern::Comparison(BinaryOp::Le, rhs, span)
            }
            TokenKind::Ge => {
                self.advance(); // consume >=
                let rhs = Box::new(self.parse_addition()?);
                let span = token.span.to(&rhs.span());
                Pattern::Comparison(BinaryOp::Ge, rhs, span)
            }
            TokenKind::Eq => {
                self.advance(); // consume ==
                let rhs = Box::new(self.parse_addition()?);
                let span = token.span.to(&rhs.span());
                Pattern::Comparison(BinaryOp::Eq, rhs, span)
            }
            TokenKind::Neq => {
                self.advance(); // consume <>
                let rhs = Box::new(self.parse_addition()?);
                let span = token.span.to(&rhs.span());
                Pattern::Comparison(BinaryOp::Neq, rhs, span)
            }
            // Identifier pattern: variable reference — equality or containment at runtime
            TokenKind::Ident(name) => {
                let name = name.clone();
                self.advance(); // consume identifier
                Pattern::Ident(name, token.span)
            }
            TokenKind::Hash if self.type_symbol_ahead().is_some() => return Err(self.type_symbol_refused()),
            _ => {
                return Err(Diagnostic::error(format!(
                    "expected pattern, found {}",
                    token.kind.quoted()
                ))
                .with_span(token.span));
            }
        };

        Ok(pattern)
    }
}
