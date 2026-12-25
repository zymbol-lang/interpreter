//! Expression parsing for Zymbol-Lang
//!
//! Handles parsing of all expression types following operator precedence:
//! 1. Pipe operator (|>)
//! 2. Logical OR (||)
//! 3. Logical AND (&&)
//! 4. Comparison (==, <>, <, >, <=, >=)
//! 5. Range (a..b, a..b:step) — each part an addition (BUG-ZYE-009)
//! 6. Addition/Subtraction (+, -)
//! 7. Multiplication/Division/Modulo (*, /, %)
//! 8. Power (^) - right-associative
//! 9. Unary operators (!, -, +)

use zymbol_ast::{BinaryExpr, Expr, UnaryExpr};
use zymbol_common::BinaryOp;
use zymbol_error::Diagnostic;
use zymbol_lexer::TokenKind;
use crate::Parser;

impl Parser {
    /// Parse expression (entry point)
    pub(crate) fn parse_expr(&mut self) -> Result<Expr, Diagnostic> {
        // No longer parses comma expressions - use multiple expressions in Output instead
        // Parse pipe expressions which have higher precedence than logic_or
        self.parse_pipe()
    }

    /// Parse pipe expression: expr |> func(_)
    pub(crate) fn parse_pipe(&mut self) -> Result<Expr, Diagnostic> {
        let mut left = self.parse_logic_or()?;

        // Handle pipe operator: left |> callable(args)
        while matches!(self.peek().kind, TokenKind::PipeOp) {
            self.advance(); // consume |>

            // Parse the callable (identifier, lambda, member access, but NOT function calls)
            // We need to parse postfix operations like indexing and member access, but NOT function calls
            let callable = self.parse_postfix_without_calls()?;

            // Implicit first-position pipe: x |> f  ≡  f(x)
            if !matches!(self.peek().kind, TokenKind::LParen) {
                let span = left.span().to(&callable.span());
                left = Expr::Pipe(zymbol_ast::PipeExpr {
                    left: Box::new(left),
                    callable: Box::new(callable),
                    arguments: vec![zymbol_ast::PipeArg::Placeholder],
                    implicit: true,
                    span,
                });
                continue;
            }
            self.advance(); // consume (

            // Parse arguments with _ placeholders
            let mut arguments = Vec::new();

            if !matches!(self.peek().kind, TokenKind::RParen) {
                loop {
                    // Check for _ placeholder
                    if matches!(self.peek().kind, TokenKind::Underscore) {
                        self.advance(); // consume _
                        arguments.push(zymbol_ast::PipeArg::Placeholder);
                    } else {
                        // Regular expression argument
                        let arg_expr = self.parse_logic_or()?;
                        arguments.push(zymbol_ast::PipeArg::Expr(arg_expr));
                    }

                    if matches!(self.peek().kind, TokenKind::Comma) {
                        self.advance(); // consume ,
                    } else {
                        break;
                    }
                }
            }

            // Expect )
            let rparen_token = self.peek().clone();
            if !matches!(rparen_token.kind, TokenKind::RParen) {
                return Err(Diagnostic::error("expected ')' after pipe arguments")
                    .with_span(rparen_token.span)
                    .with_help("pipe syntax: value |> func(_)"));
            }
            self.advance(); // consume )

            let span = left.span().to(&rparen_token.span);

            // Create pipe expression
            left = Expr::Pipe(zymbol_ast::PipeExpr {
                left: Box::new(left),
                callable: Box::new(callable),
                arguments,
                implicit: false,
                span,
            });
        }

        Ok(left)
    }

    /// Parse a match arm value expression.
    /// Like parse_expr but does not consume bare comparison operators (`<`, `>`, `<=`, `>=`, `==`, `<>`)
    /// at the top level — these would be ambiguous with the next arm's comparison pattern.
    /// Comparison operators are still valid inside parentheses.
    pub(crate) fn parse_match_arm_value(&mut self) -> Result<Expr, Diagnostic> {
        self.parse_pipe_no_comparison()
    }

    fn parse_pipe_no_comparison(&mut self) -> Result<Expr, Diagnostic> {
        let mut left = self.parse_logic_or_no_comparison()?;
        while matches!(self.peek().kind, TokenKind::PipeOp) {
            self.advance();
            let callable = self.parse_postfix_without_calls()?;
            // Implicit first-position pipe: x |> f  ≡  f(x)
            if !matches!(self.peek().kind, TokenKind::LParen) {
                let span = left.span().to(&callable.span());
                left = Expr::Pipe(zymbol_ast::PipeExpr {
                    left: Box::new(left),
                    callable: Box::new(callable),
                    arguments: vec![zymbol_ast::PipeArg::Placeholder],
                    implicit: true,
                    span,
                });
                continue;
            }
            self.advance();
            let mut arguments = Vec::new();
            if !matches!(self.peek().kind, TokenKind::RParen) {
                loop {
                    if matches!(self.peek().kind, TokenKind::Underscore) {
                        self.advance();
                        arguments.push(zymbol_ast::PipeArg::Placeholder);
                    } else {
                        let arg_expr = self.parse_logic_or_no_comparison()?;
                        arguments.push(zymbol_ast::PipeArg::Expr(arg_expr));
                    }
                    if !matches!(self.peek().kind, TokenKind::Comma) { break; }
                    self.advance();
                }
            }
            let end_paren = self.peek().clone();
            self.advance(); // consume )
            let span = left.span().to(&end_paren.span);
            left = Expr::Pipe(zymbol_ast::PipeExpr {
                left: Box::new(left),
                callable: Box::new(callable),
                arguments,
                implicit: false,
                span,
            });
        }
        Ok(left)
    }

    fn parse_logic_or_no_comparison(&mut self) -> Result<Expr, Diagnostic> {
        let mut left = self.parse_logic_and_no_comparison()?;
        while matches!(self.peek().kind, TokenKind::Or) {
            self.advance();
            let right = self.parse_logic_and_no_comparison()?;
            let span = left.span().to(&right.span());
            left = Expr::Binary(BinaryExpr::new(BinaryOp::Or, Box::new(left), Box::new(right), span));
        }
        Ok(left)
    }

    fn parse_logic_and_no_comparison(&mut self) -> Result<Expr, Diagnostic> {
        // Skips parse_comparison and goes directly to the range level
        // so bare comparison ops don't consume the next match arm's pattern
        let mut left = self.parse_range()?;
        while matches!(self.peek().kind, TokenKind::And) {
            self.advance();
            let right = self.parse_range()?;
            let span = left.span().to(&right.span());
            left = Expr::Binary(BinaryExpr::new(BinaryOp::And, Box::new(left), Box::new(right), span));
        }
        Ok(left)
    }

    /// Parse logical OR expression: ||
    pub(crate) fn parse_logic_or(&mut self) -> Result<Expr, Diagnostic> {
        let mut left = self.parse_logic_and()?;

        while matches!(self.peek().kind, TokenKind::Or) {
            let _op_token = self.advance();
            let right = self.parse_logic_and()?;
            let span = left.span().to(&right.span());

            left = Expr::Binary(BinaryExpr::new(
                BinaryOp::Or,
                Box::new(left),
                Box::new(right),
                span,
            ));
        }

        Ok(left)
    }

    /// Parse logical AND expression: &&
    pub(crate) fn parse_logic_and(&mut self) -> Result<Expr, Diagnostic> {
        let mut left = self.parse_comparison()?;

        while matches!(self.peek().kind, TokenKind::And) {
            let _op_token = self.advance();
            let right = self.parse_comparison()?;
            let span = left.span().to(&right.span());

            left = Expr::Binary(BinaryExpr::new(
                BinaryOp::And,
                Box::new(left),
                Box::new(right),
                span,
            ));
        }

        Ok(left)
    }

    /// Parse comparison expression: ==, <>, <, >, <=, >=
    pub(crate) fn parse_comparison(&mut self) -> Result<Expr, Diagnostic> {
        let mut left = self.parse_range()?;

        while matches!(
            self.peek().kind,
            TokenKind::Eq | TokenKind::Neq | TokenKind::Lt | TokenKind::Gt | TokenKind::Le | TokenKind::Ge
        ) {
            let op_token = self.advance();
            let op = match op_token.kind {
                TokenKind::Eq => BinaryOp::Eq,
                TokenKind::Neq => BinaryOp::Neq,
                TokenKind::Lt => BinaryOp::Lt,
                TokenKind::Gt => BinaryOp::Gt,
                TokenKind::Le => BinaryOp::Le,
                TokenKind::Ge => BinaryOp::Ge,
                _ => unreachable!(),
            };

            let right = self.parse_range()?;
            let span = left.span().to(&right.span());

            left = Expr::Binary(BinaryExpr::new(op, Box::new(left), Box::new(right), span));
        }

        Ok(left)
    }

    /// Parse addition/subtraction: +, -
    pub(crate) fn parse_addition(&mut self) -> Result<Expr, Diagnostic> {
        let mut left = self.parse_multiplication()?;

        while matches!(self.peek().kind, TokenKind::Plus | TokenKind::Minus) {
            let op_token = self.advance();
            let op = match op_token.kind {
                TokenKind::Plus => BinaryOp::Add,
                TokenKind::Minus => BinaryOp::Sub,
                _ => unreachable!(),
            };

            let right = self.parse_multiplication()?;
            let span = left.span().to(&right.span());

            left = Expr::Binary(BinaryExpr::new(op, Box::new(left), Box::new(right), span));
        }

        Ok(left)
    }

    /// Parse multiplication/division/modulo: *, /, %
    pub(crate) fn parse_multiplication(&mut self) -> Result<Expr, Diagnostic> {
        let mut left = self.parse_power()?;

        while matches!(
            self.peek().kind,
            TokenKind::Star | TokenKind::Slash | TokenKind::SlashBang | TokenKind::Percent
        ) {
            let op_token = self.advance();
            let op = match op_token.kind {
                TokenKind::Star => BinaryOp::Mul,
                TokenKind::Slash => BinaryOp::Div,
                TokenKind::SlashBang => BinaryOp::IntDiv,
                TokenKind::Percent => BinaryOp::Mod,
                _ => unreachable!(),
            };

            let right = self.parse_power()?;
            let span = left.span().to(&right.span());

            left = Expr::Binary(BinaryExpr::new(op, Box::new(left), Box::new(right), span));
        }

        Ok(left)
    }

    /// Parse power/exponentiation: ^ (right-associative)
    pub(crate) fn parse_power(&mut self) -> Result<Expr, Diagnostic> {
        let left = self.parse_postfix()?;

        // Power is right-associative: 2^3^4 = 2^(3^4) not (2^3)^4
        if matches!(self.peek().kind, TokenKind::Caret) {
            self.advance(); // consume ^
            let right = self.parse_power()?; // recursive call for right-associativity
            let span = left.span().to(&right.span());

            Ok(Expr::Binary(BinaryExpr::new(
                BinaryOp::Pow,
                Box::new(left),
                Box::new(right),
                span,
            )))
        } else {
            Ok(left)
        }
    }

    /// Parse unary operators: !, -, +
    /// A unary operator and its operand, postfix included: `-v[1]` is
    /// `-(v[1])`, `!seen$? x` is `!(seen$? x)`, `-d.k` is `-(d.k)`.
    pub(crate) fn parse_unary(&mut self) -> Result<Expr, Diagnostic> {
        self.parse_prefixed(|p| {
            let primary = p.parse_primary_expr()?;
            p.parse_postfix_ops(primary)
        })
    }

    /// Zero or more of `!`, `-`, `+`, then `operand`, which is where each
    /// caller says what a postfix is in its context: the general one, the
    /// structural one without `$` operations, or the one inside `>>`.
    ///
    /// The postfix binds tighter than the unary (GLB-145, decided by the author
    /// on 2026-10-21). It used to be the other way round in the Rust engines:
    /// `-v[1]` was `(-v)[1]`, which negates an array and can only fail, while
    /// `-f()` was already `-(f())` because a call is recognised inside the
    /// primary, and zyjs read every one of them as this does now. `^` is not
    /// a postfix and is unchanged: `-2 ^ 2` is `(-2) ^ 2` = 4.
    pub(crate) fn parse_prefixed(
        &mut self,
        operand: fn(&mut Self) -> Result<Expr, Diagnostic>,
    ) -> Result<Expr, Diagnostic> {
        let token = self.peek().clone();
        let op = match token.kind {
            TokenKind::Not => zymbol_common::UnaryOp::Not,
            TokenKind::Minus => zymbol_common::UnaryOp::Neg,
            TokenKind::Plus => zymbol_common::UnaryOp::Pos,
            _ => return operand(self),
        };
        self.advance(); // consume the operator
        let inner = self.parse_prefixed(operand)?; // chained: !!x, -+x
        let span = token.span.to(&inner.span());
        Ok(Expr::Unary(UnaryExpr::new(op, Box::new(inner), span)))
    }

    /// Parse an output item for Haskell-style output: >> expr1 expr2 ...
    ///
    /// This method handles:
    /// - Unary operators: -95, !flag, +a
    /// - Primary expressions: literals, identifiers, arrays, tuples, (expr)
    /// - Postfix for identifiers: arr[0], obj.field, func()
    /// - Arithmetic, at full precedence: + - * / % ^ and a leading unary
    /// - But NOT comparison or the logical operators: `>> 1 == 1 ¶` is refused,
    ///   and `>> (1 == 1) ¶` is the form that works. Arguments are juxtaposed,
    ///   so the parser has to decide where one ends, and `<`/`>` are the same
    ///   characters that open `<#`, `<~` and close `>>|`.
    ///
    /// So:          >> "i=" i ¶             (two items, juxtaposed)
    /// And also:    >> arr[0] ¶             (indexed access)
    /// And also:    >> -7 % 3 ¶             (-1: the unary is a term, not the
    ///                                      end of the argument)
    ///
    /// One trap, deliberate and worth stating because this comment used to claim
    /// the opposite: **`- ` and `+` join two arguments, they do not separate
    /// them.** `>> "Score: " -95 ¶` is `"Score: " - 95`, an arithmetic error on a
    /// string — not two items. `>> "Score: " (-95) ¶` is the form that prints
    /// both. Every engine agrees on this, which is why no suite ever flagged it.
    pub(crate) fn parse_output_item(&mut self) -> Result<Expr, Diagnostic> {
        // Addition/subtraction level — lowest binary precedence in output context.
        // Supports numeric arithmetic: >> "Suma: " 10 + 5 ¶  (single item = 15)
        //                              >> a - b ¶             (single item = a-b)
        // Note: + with strings is a type error; use juxtaposition for multi-value output.
        let mut expr = self.parse_output_item_mul()?;

        while matches!(self.peek().kind, TokenKind::Plus | TokenKind::Minus) {
            let op_token = self.advance(); // consume + or -
            let op = match op_token.kind {
                TokenKind::Plus  => BinaryOp::Add,
                TokenKind::Minus => BinaryOp::Sub,
                _ => unreachable!(),
            };
            let right = self.parse_output_item_mul()?;
            let span = expr.span().to(&right.span());
            expr = Expr::Binary(BinaryExpr::new(op, Box::new(expr), Box::new(right), span));
        }

        Ok(expr)
    }

    /// Multiplication/division level for output items (higher precedence than +/-)
    /// Supports: >> "Result: " 10 * 5 ¶  → outputs "Result: 50"
    fn parse_output_item_mul(&mut self) -> Result<Expr, Diagnostic> {
        // A leading unary is handled one level down, in parse_output_item_term,
        // and that placement is the whole of the fix for DI-03. This function
        // used to `return self.parse_unary()` on seeing `-` or `!`, which closed
        // the argument on the spot: the `* / %` loop below never ran, so `>> 7 %
        // 3` printed 1 while `>> -7 % 3` was a parse error, and `-3 * 4`,
        // `-2 * -3` and `-2 ^ 2` failed with it. The rule that came out of that
        // — `%` works, but not after a minus — is not one anybody could learn.
        let mut expr = self.parse_output_item_term()?;

        // Allow * / % with proper precedence
        while matches!(self.peek().kind, TokenKind::Star | TokenKind::Slash | TokenKind::SlashBang | TokenKind::Percent) {
            let op_token = self.advance();
            let op = match op_token.kind {
                TokenKind::Star    => BinaryOp::Mul,
                TokenKind::Slash   => BinaryOp::Div,
                TokenKind::SlashBang => BinaryOp::IntDiv,
                TokenKind::Percent => BinaryOp::Mod,
                _ => unreachable!(),
            };
            let right = self.parse_output_item_term()?;
            let span = expr.span().to(&right.span());
            expr = Expr::Binary(BinaryExpr::new(op, Box::new(expr), Box::new(right), span));
        }

        Ok(expr)
    }

    /// Parse a power-level term for output items (highest binary precedence).
    /// Handles primary expressions, postfix ops, and ^ (right-associative).
    fn parse_output_item_term(&mut self) -> Result<Expr, Diagnostic> {
        // A leading unary (`-5`, `!flag`, `+a`, and `a * -b` in the middle of a
        // product) is a *term*, not a whole argument, so `*`, `/`, `%` and `^`
        // still apply to it afterwards. `+` joined `-` and `!` here for GLB-127:
        // the unary plus reached `parse_unary` with GLB-019 and not this path,
        // so `b = +a` worked and `>> +a` was a syntax error.
        //
        // It has to be parsed at this level rather than above because `^` is
        // handled here, and the unary binds tighter than `^` everywhere else in
        // the language: `-2 ^ 2` is `(-2) ^ 2` = 4. Parsing it one level up
        // would leave `^` to start a new output argument.
        //
        // The operand of a unary takes its postfix first, with this context's
        // postfix parser: `>> -v[1]` is `-(v[1])` and `>> -v$#` is `-(v$#)`,
        // as everywhere else (GLB-145). The question DI-03 left open — it
        // wrote `>> -(arr$#)` as the form that works — was that one.
        let mut expr = self.parse_prefixed(|p| {
            // Primary, then postfix operations (collection ops, indexing,
            // member access, calls)
            let primary = p.parse_primary_expr()?;
            p.parse_output_item_postfix(primary)
        })?;

        // Handle ^ (power) — right-associative, highest binary precedence.
        // Right-recursive call so 2^3^4 = 2^(3^4).
        if matches!(self.peek().kind, TokenKind::Caret) {
            self.advance(); // consume ^
            let right = self.parse_output_item_term()?;
            let span = expr.span().to(&right.span());
            expr = Expr::Binary(BinaryExpr::new(
                BinaryOp::Pow,
                Box::new(expr),
                Box::new(right),
                span,
            ));
        }

        Ok(expr)
    }

    /// Parse postfix operations for output items.
    /// Handles structural ops ([], ., ()) and all collection operators ($#, $+, $-, etc.)
    /// so they can be used directly in >> without extra parentheses.
    fn parse_output_item_postfix(&mut self, mut expr: Expr) -> Result<Expr, Diagnostic> {
        use zymbol_ast::{IndexExpr, MemberAccessExpr, FunctionCallExpr, TypeMetadataExpr};

        loop {
            let token = self.peek().clone();
            // Stop if next token is on a different source line than the current expression.
            // This prevents >>~ items greedily consuming `[`, `.`, `(` from the next line.
            if token.span.start.line != expr.span().start.line {
                break;
            }
            match token.kind {
                // ── Structural postfix ────────────────────────────────────────
                TokenKind::LBracket => {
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

                    let field_token = self.peek().clone();
                    let field_name = if let TokenKind::Ident(ref name) = field_token.kind {
                        name.clone()
                    } else {
                        return Err(Diagnostic::error("expected field name after '.'")
                            .with_span(field_token.span));
                    };
                    self.advance(); // consume identifier

                    let span = expr.span().to(&field_token.span);
                    expr = Expr::MemberAccess(MemberAccessExpr::new(
                        Box::new(expr),
                        field_name,
                        span,
                    ));
                }
                TokenKind::LParen => {
                    // BUG-06: only form a function call if the base expression is callable.
                    // Literals (string, int, bool, char, float) are never callable — a `(`
                    // following a literal in `>>` context starts a new parenthesized output
                    // item, not a function call. Without this guard:
                    //   >> "label" (expr) ¶  →  FunctionCall("label", [expr])  →  runtime error
                    // Any non-literal expression may evaluate to a Function at runtime.
                    let is_literal = matches!(expr.unwrap_group(), Expr::Literal(_));
                    if is_literal {
                        break;
                    }

                    self.advance(); // consume (

                    let mut arguments = Vec::new();
                    let mut out_args: Vec<usize> = Vec::new();
                    if !matches!(self.peek().kind, TokenKind::RParen) {
                        loop {
                            arguments.push(self.parse_expr()?);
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

                    let rparen_token = self.peek().clone();
                    if !matches!(rparen_token.kind, TokenKind::RParen) {
                        return Err(Diagnostic::error("expected ')' after arguments")
                            .with_span(rparen_token.span));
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
                // ── Collection operators ──────────────────────────────────────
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
}
