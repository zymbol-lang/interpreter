//! Collection operation parsing for Zymbol-Lang
//!
//! Handles parsing of all collection operators:
//! - $# (length/size)
//! - $+ (append element by value)
//! - $+[i] val (insert element at position — DollarPlusLBracket)
//! - $- val (remove first occurrence of value)
//! - $-- val (remove all occurrences of value)
//! - $-[i] (remove element at index — DollarMinusLBracket)
//! - $-[i..j] (remove range of elements — DollarMinusLBracket)
//! - $? (contains/search by value)
//! - $?? (find all indices of value)
//! - $~ (update element at index)
//! - $[ (slice with range)
//! - $> (map - transform collection)
//! - $| (filter - select elements)
//! - $< (reduce - accumulate)

use zymbol_ast::{
    BinaryExpr, CollectionAppendExpr, CollectionContainsExpr, CollectionInsertExpr,
    CollectionLengthExpr, CollectionRemoveAllExpr, CollectionRemoveAtExpr,
    CollectionRemoveRangeExpr, CollectionRemoveValueExpr, CollectionUpdateExpr,
    CollectionSliceExpr, CollectionSortExpr, Expr,
};
use zymbol_common::BinaryOp;
use zymbol_error::Diagnostic;
use zymbol_lexer::TokenKind;
use crate::Parser;

impl Parser {
    /// A `(` or `[` on the same line right after an operator that takes no
    /// operand — `$#`, `$^+`, `$^-`, and `$++` with no item — is refused here,
    /// in every context (GLB-076, decided 2026-10-03). It used to end the
    /// statement in an assignment (`unexpected '[' at statement level`, with a
    /// help about destructuring) and to index or call the result inside `>>`,
    /// so one program meant two things. Each case has its own complete text, so
    /// the message inventory reads the same construction in zyjs.
    pub(crate) fn refuse_after_operandless(&self, op: TokenKind, op_line: u32) -> Result<(), Diagnostic> {
        let next = self.peek();
        if next.span.start.line != op_line {
            return Ok(());
        }
        let (message, help) = match (op, &next.kind) {
            (TokenKind::DollarHash, TokenKind::LBracket) => (
                "unexpected '[' after '$#'",
                "to index the result, put the operation in parentheses: (c$#)[i]"),
            (TokenKind::DollarCaretPlus, TokenKind::LBracket) => (
                "unexpected '[' after '$^+'",
                "to index the result, put the operation in parentheses: (c$^+)[i]"),
            (TokenKind::DollarCaretMinus, TokenKind::LBracket) => (
                "unexpected '[' after '$^-'",
                "to index the result, put the operation in parentheses: (c$^-)[i]"),
            (TokenKind::DollarPlusPlus, TokenKind::LBracket) => (
                "unexpected '[' after '$++'",
                "'$++' appends the items written after it; to insert at a position, use c$+[i] value"),
            (TokenKind::DollarHash, TokenKind::LParen) => (
                "unexpected '(' after '$#'",
                "'$#' takes nothing; to use its result, put the operation in parentheses: (c$#)"),
            (TokenKind::DollarCaretPlus, TokenKind::LParen) => (
                "unexpected '(' after '$^+'",
                "'$^+' sorts in natural order and takes no comparator; to sort with one, use c$^ (a, b -> a < b)"),
            (TokenKind::DollarCaretMinus, TokenKind::LParen) => (
                "unexpected '(' after '$^-'",
                "'$^-' sorts in natural order and takes no comparator; to sort with one, use c$^ (a, b -> a > b)"),
            _ => return Ok(()),
        };
        Err(Diagnostic::error(message).with_span(next.span).with_help(help))
    }

    /// Parse collection length: collection$#
    pub(crate) fn parse_collection_length(&mut self, collection: Expr) -> Result<Expr, Diagnostic> {
        let op_token = self.advance(); // consume $#
        self.refuse_after_operandless(TokenKind::DollarHash, op_token.span.start.line)?;
        let span = collection.span().to(&op_token.span);

        Ok(Expr::CollectionLength(CollectionLengthExpr::new(
            Box::new(collection),
            span,
        )))
    }

    /// Parse collection append: collection$+ element
    pub(crate) fn parse_collection_append(&mut self, collection: Expr) -> Result<Expr, Diagnostic> {
        let start_span = collection.span();
        self.advance(); // consume $+

        let element = self.parse_postfix_structural()?; // Stop before next $+ to allow chaining
        let span = start_span.to(&element.span());

        Ok(Expr::CollectionAppend(CollectionAppendExpr::new(
            Box::new(collection),
            Box::new(element),
            span,
        )))
    }

    /// Parse collection remove value: collection$- value
    /// Removes the first occurrence of value (by value, not by index)
    ///
    /// The value is read as the element of `$+` is, up to the next `$`: `a$- 1$- 2`
    /// takes out two, and was `a$- (1$- 2)` until 2026-12-29.
    pub(crate) fn parse_collection_remove(&mut self, collection: Expr) -> Result<Expr, Diagnostic> {
        let start_span = collection.span();
        self.advance(); // consume $-

        let value = self.parse_postfix_structural()?;
        let span = start_span.to(&value.span());

        Ok(Expr::CollectionRemoveValue(CollectionRemoveValueExpr::new(
            Box::new(collection),
            Box::new(value),
            span,
        )))
    }

    /// Parse collection remove all: collection$-- value
    /// Removes all occurrences of value.
    /// Emits a migration error if followed by '[' (retired $--[pos:n] syntax).
    pub(crate) fn parse_collection_remove_all(&mut self, collection: Expr) -> Result<Expr, Diagnostic> {
        let start_span = collection.span();
        self.advance(); // consume $--

        // Retired $--[position:count] syntax
        if matches!(self.peek().kind, TokenKind::LBracket) {
            let bracket_token = self.peek().clone();
            return Err(Diagnostic::error("$--[position:count] is retired — use $-[start..end] instead")
                .with_span(bracket_token.span)
                .with_help("v0.0.2: s$--[0:6] → s$-[0..6]"));
        }

        let value = self.parse_postfix_structural()?; // as in `$-`
        let span = start_span.to(&value.span());

        Ok(Expr::CollectionRemoveAll(CollectionRemoveAllExpr::new(
            Box::new(collection),
            Box::new(value),
            span,
        )))
    }

    /// Parse collection insert: collection$+[index] element
    /// `DollarPlusLBracket` (`$+[`) is a single token — the `[` is already consumed.
    pub(crate) fn parse_collection_insert(&mut self, collection: Expr) -> Result<Expr, Diagnostic> {
        let start_span = collection.span();
        self.advance(); // consume $+[

        // Parse index expression
        let index = self.parse_expr()?;

        // Expect ]
        let close = self.peek().clone();
        if !matches!(close.kind, TokenKind::RBracket) {
            return Err(Diagnostic::error("expected ']' after index in $+[index]")
                .with_span(close.span)
                .with_help("insert syntax: collection$+[index] element"));
        }
        self.advance(); // consume ]

        // The element, as in `$+`: the next operator applies to the result
        let element = self.parse_postfix_structural()?;
        let span = start_span.to(&element.span());

        Ok(Expr::CollectionInsert(CollectionInsertExpr::new(
            Box::new(collection),
            Box::new(index),
            Box::new(element),
            span,
        )))
    }

    /// Parse collection remove positional: collection$-[index] or collection$-[start..end]
    /// `DollarMinusLBracket` (`$-[`) is a single token — the `[` is already consumed.
    pub(crate) fn parse_collection_remove_positional(&mut self, collection: Expr) -> Result<Expr, Diagnostic> {
        let start_span = collection.span();
        self.advance(); // consume $-[

        // Case: $-[..end] or $-[..] — open start range
        if matches!(self.peek().kind, TokenKind::DotDot) {
            self.advance(); // consume ..
            let end = if !matches!(self.peek().kind, TokenKind::RBracket) {
                Some(Box::new(self.parse_slice_bound()?))
            } else {
                None // $-[..] → remove all (empty collection)
            };
            let close = self.peek().clone();
            if !matches!(close.kind, TokenKind::RBracket) {
                return Err(Diagnostic::error("expected ']' after range")
                    .with_span(close.span)
                    .with_help("range syntax: $-[..end] or $-[..]"));
            }
            self.advance(); // consume ]
            let span = start_span.to(&close.span);
            return Ok(Expr::CollectionRemoveRange(CollectionRemoveRangeExpr::new(
                Box::new(collection), None, end, span,
            )));
        }

        // The first expression, read as a slice bound: a postfix expression with
        // `+`/`-`, which stops before `..` and `:`. It used to be a bare postfix
        // expression, so `a$-[i - 1]` was refused here while `a$[i - 1..i]`,
        // `a$+[i - 1] v` and `a[i - 1]` were taken, and the browser engine took
        // all four (GLB-116).
        let first = self.parse_slice_bound()?;

        // Case: $-[start..end] or $-[start..] — range with explicit start
        if matches!(self.peek().kind, TokenKind::DotDot) {
            self.advance(); // consume ..
            let end = if !matches!(self.peek().kind, TokenKind::RBracket) {
                Some(Box::new(self.parse_slice_bound()?))
            } else {
                None // $-[start..] → remove from start to end
            };
            let close = self.peek().clone();
            if !matches!(close.kind, TokenKind::RBracket) {
                return Err(Diagnostic::error("expected ']' after range")
                    .with_span(close.span)
                    .with_help("range syntax: $-[start..end] or $-[start..]"));
            }
            self.advance(); // consume ]
            let span = start_span.to(&close.span);
            return Ok(Expr::CollectionRemoveRange(CollectionRemoveRangeExpr::new(
                Box::new(collection), Some(Box::new(first)), end, span,
            )));
        }

        // Case: $-[start:count] — count-based range (alternative syntax)
        if matches!(self.peek().kind, TokenKind::Colon) {
            self.advance(); // consume :
            let count = self.parse_slice_bound()?;
            let close = self.peek().clone();
            if !matches!(close.kind, TokenKind::RBracket) {
                return Err(Diagnostic::error("expected ']' after count")
                    .with_span(close.span)
                    .with_help("count-based range syntax: $-[start:count]"));
            }
            self.advance(); // consume ]
            let span = start_span.to(&close.span);
            return Ok(Expr::CollectionRemoveRange(CollectionRemoveRangeExpr::new_count(
                Box::new(collection), Some(Box::new(first)), Some(Box::new(count)), span,
            )));
        }

        // Case: $-[index] — single positional remove
        let close = self.peek().clone();
        if !matches!(close.kind, TokenKind::RBracket) {
            return Err(Diagnostic::error("expected ']', '..', or ':' after index")
                .with_span(close.span)
                .with_help("remove syntax: $-[index], $-[start..end], or $-[start:count]"));
        }
        self.advance(); // consume ]
        let span = start_span.to(&close.span);
        Ok(Expr::CollectionRemoveAt(CollectionRemoveAtExpr::new(
            Box::new(collection),
            Box::new(first),
            span,
        )))
    }

    /// Parse collection contains: collection$? element
    pub(crate) fn parse_collection_contains(&mut self, collection: Expr) -> Result<Expr, Diagnostic> {
        let start_span = collection.span();
        self.advance(); // consume $?

        let element = self.parse_postfix_structural()?; // The element to search, as in `$-`
        let span = start_span.to(&element.span());

        Ok(Expr::CollectionContains(CollectionContainsExpr::new(
            Box::new(collection),
            Box::new(element),
            span,
        )))
    }

    /// Parse collection update: collection[index]$~ value
    pub(crate) fn parse_collection_update(&mut self, target: Expr) -> Result<Expr, Diagnostic> {
        let start_span = target.span();

        // Target must name one place: `arr[i]`, `arr[i>j>k]` or `d.k`.
        //
        // The dot was missing, and only here — it reaches a dictionary key
        // everywhere else in the language, reading included (COLLECTIONS.md).
        // Nothing said it could not write; the asymmetry was inherited, not
        // decided. A module access (`m::f`) is not a place and stays out.
        let is_place = match target.unwrap_group() {
            Expr::Index(_) | Expr::DeepIndex(_) => true,
            Expr::MemberAccess(ma) => !ma.is_module_access,
            _ => false,
        };
        if !is_place {
            // A range selects several places, and a write reaches one (GLB-077).
            let help = if crate::is_ranged_path(&target) {
                crate::RANGE_IN_PATH
            } else {
                "use: arr[i]$~ value, arr[i>j]$~ value, or d.key$~ value"
            };
            return Err(Diagnostic::error("collection update ($~) requires a place to write")
                .with_span(start_span)
                .with_help(help));
        }

        self.advance(); // consume $~

        // BUG-ZYB-002: the value is a full expression, juxtaposition included —
        // the same thing the right-hand side of `=` accepts, because this is an
        // assignment: `d[k]$~ v` is how a collection is written into.
        //
        // It used to be `parse_postfix()`, which stops after one postfix
        // expression, and the rest of the line was left to be parsed as a
        // separate statement. `d["a"]$~ "" v` therefore assigned `""` and left
        // `v` behind as a bare identifier — a statement with no effect and no
        // diagnostic (ERROR-ZYB-001), so the value vanished in silence. The
        // three-piece form `d[k]$~ "pre" v "post"` did raise a parse error,
        // because a string cannot begin a statement: the two-piece case was the
        // only quiet one, and the common one.
        //
        // The cost was found in ZyBank: configuration read from a JSON file
        // arrived with every value empty and the program started on defaults as
        // though the file were missing. No error, no warning.
        //
        // `$+` was never the counter-example the first report took it for.
        // `t = s$+ "" v` concatenates because the *assignment* juxtaposes, not
        // because `$+` does — `a$+ "" v` on an array of Ints still fails on the
        // `""` alone. The asymmetry was between an assignment and an edit
        // statement, and this is the edit statement catching up.
        let value = self.parse_expr_juxt()?;
        let span = start_span.to(&value.span());

        Ok(Expr::CollectionUpdate(CollectionUpdateExpr::new(
            Box::new(target),
            Box::new(value),
            span,
        )))
    }

    /// Parse a bound of a ranged bracket — a slice's `$[a..b]`, a removal's
    /// `$-[i]`, `$-[a..b]`, `$-[a:n]`: arithmetic over postfix expressions, with
    /// the usual precedence, that never reads `..` or `:` — those separate the
    /// bounds here. The general expression grammar cannot be used: there `..`
    /// binds tighter than arithmetic, so `i - 1..i` would be `i - (1..i)`.
    ///
    /// It read `+` and `-` only (GAP-001), so `a$[i * 2..n]` was refused while
    /// `a[i * 2]` and `a$+[i * 2] v` were taken, and the browser engine took
    /// all of them (GLB-116).
    pub(crate) fn parse_slice_bound(&mut self) -> Result<Expr, Diagnostic> {
        let mut left = self.parse_slice_bound_term()?;
        while matches!(self.peek().kind, TokenKind::Plus | TokenKind::Minus) {
            let op_token = self.advance();
            let op = match op_token.kind {
                TokenKind::Plus  => BinaryOp::Add,
                TokenKind::Minus => BinaryOp::Sub,
                _ => unreachable!(),
            };
            let right = self.parse_slice_bound_term()?;
            let span = left.span().to(&right.span());
            left = Expr::Binary(BinaryExpr::new(op, Box::new(left), Box::new(right), span));
        }
        Ok(left)
    }

    /// `*`, `/`, `%` inside a bound.
    fn parse_slice_bound_term(&mut self) -> Result<Expr, Diagnostic> {
        let mut left = self.parse_slice_bound_power()?;
        while matches!(self.peek().kind, TokenKind::Star | TokenKind::Slash | TokenKind::SlashBang | TokenKind::Percent) {
            let op_token = self.advance();
            let op = match op_token.kind {
                TokenKind::Star    => BinaryOp::Mul,
                TokenKind::Slash   => BinaryOp::Div,
                TokenKind::SlashBang => BinaryOp::IntDiv,
                TokenKind::Percent => BinaryOp::Mod,
                _ => unreachable!(),
            };
            let right = self.parse_slice_bound_power()?;
            let span = left.span().to(&right.span());
            left = Expr::Binary(BinaryExpr::new(op, Box::new(left), Box::new(right), span));
        }
        Ok(left)
    }

    /// `^` inside a bound, right-associative as everywhere.
    fn parse_slice_bound_power(&mut self) -> Result<Expr, Diagnostic> {
        let left = self.parse_postfix()?;
        if matches!(self.peek().kind, TokenKind::Caret) {
            self.advance(); // consume ^
            let right = self.parse_slice_bound_power()?;
            let span = left.span().to(&right.span());
            return Ok(Expr::Binary(BinaryExpr::new(BinaryOp::Pow, Box::new(left), Box::new(right), span)));
        }
        Ok(left)
    }

    pub(crate) fn parse_collection_slice(&mut self, collection: Expr) -> Result<Expr, Diagnostic> {
        let start_span = collection.span();
        self.advance(); // consume $[

        let mut start = None;
        let mut end = None;

        // Check if starts with .. (e.g., $[..end])
        if !matches!(self.peek().kind, TokenKind::DotDot) {
            start = Some(Box::new(self.parse_slice_bound()?));
        }

        // Case: $[start:count] — count-based slice (alternative syntax)
        if start.is_some() && matches!(self.peek().kind, TokenKind::Colon) {
            self.advance(); // consume :
            let count = self.parse_slice_bound()?;
            let close_token = self.peek().clone();
            if !matches!(close_token.kind, TokenKind::RBracket) {
                return Err(Diagnostic::error("expected ']' after count")
                    .with_span(close_token.span)
                    .with_help("count-based slice syntax: $[start:count]"));
            }
            self.advance(); // consume ]
            let span = start_span.to(&close_token.span);
            return Ok(Expr::CollectionSlice(CollectionSliceExpr::new_count(
                Box::new(collection),
                start,
                Some(Box::new(count)),
                span,
            )));
        }

        // Must have ..
        if !matches!(self.peek().kind, TokenKind::DotDot) {
            return Err(Diagnostic::error("expected '..', or ':' in slice")
                .with_span(self.peek().span)
                .with_help("slice syntax: $[start..end], $[..end], $[start..], or $[start:count]"));
        }
        self.advance(); // consume ..

        // Check if ends immediately (e.g., $[start..])
        if !matches!(self.peek().kind, TokenKind::RBracket) {
            end = Some(Box::new(self.parse_slice_bound()?));
        }

        // Must have closing ]
        let close_token = self.peek().clone();
        if !matches!(close_token.kind, TokenKind::RBracket) {
            return Err(Diagnostic::error("expected ']' after slice range")
                .with_span(close_token.span));
        }
        self.advance(); // consume ]

        let span = start_span.to(&close_token.span);

        Ok(Expr::CollectionSlice(CollectionSliceExpr::new(
            Box::new(collection),
            start,
            end,
            span,
        )))
    }

    /// Parse collection map: collection$> lambda
    pub(crate) fn parse_collection_map(&mut self, collection: Expr) -> Result<Expr, Diagnostic> {
        let start_span = collection.span();
        self.advance(); // consume $>

        let lambda = self.parse_lambda_or_ident()?; // Parse lambda or function reference
        let span = start_span.to(&lambda.span());

        Ok(Expr::CollectionMap(zymbol_ast::CollectionMapExpr {
            collection: Box::new(collection),
            lambda: Box::new(lambda),
            span,
        }))
    }

    /// Parse collection filter: collection$| lambda
    pub(crate) fn parse_collection_filter(&mut self, collection: Expr) -> Result<Expr, Diagnostic> {
        let start_span = collection.span();
        self.advance(); // consume $|

        let lambda = self.parse_lambda_or_ident()?; // Parse lambda or function reference
        let span = start_span.to(&lambda.span());

        Ok(Expr::CollectionFilter(zymbol_ast::CollectionFilterExpr {
            collection: Box::new(collection),
            lambda: Box::new(lambda),
            span,
        }))
    }

    /// Parse collection reduce: collection$< (initial, lambda)
    pub(crate) fn parse_collection_reduce(&mut self, collection: Expr) -> Result<Expr, Diagnostic> {
        let start_span = collection.span();
        self.advance(); // consume $<

        // Expect (
        let lparen_token = self.peek().clone();
        if !matches!(lparen_token.kind, TokenKind::LParen) {
            return Err(Diagnostic::error("expected '(' after $<")
                .with_span(lparen_token.span)
                .with_help("reduce syntax: collection$< (initial, lambda)"));
        }
        self.advance(); // consume (

        let initial = self.parse_expr()?; // Parse initial value

        // Expect ,
        let comma_token = self.peek().clone();
        if !matches!(comma_token.kind, TokenKind::Comma) {
            return Err(Diagnostic::error("expected ',' after initial value")
                .with_span(comma_token.span)
                .with_help("reduce syntax: collection$< (initial, lambda)"));
        }
        self.advance(); // consume ,

        let lambda = self.parse_lambda_or_ident()?; // Parse lambda or function reference

        // Expect )
        let close_token = self.peek().clone();
        if !matches!(close_token.kind, TokenKind::RParen) {
            return Err(Diagnostic::error("expected ')' after lambda")
                .with_span(close_token.span)
                .with_help("reduce syntax: collection$< (initial, lambda)"));
        }
        self.advance(); // consume )

        let span = start_span.to(&close_token.span);

        Ok(Expr::CollectionReduce(zymbol_ast::CollectionReduceExpr {
            collection: Box::new(collection),
            initial: Box::new(initial),
            lambda: Box::new(lambda),
            span,
        }))
    }

    /// Parse natural-order sort: collection$^+ (ascending) or collection$^- (descending).
    /// No comparator — direction is encoded in the token.
    pub(crate) fn parse_collection_sort(&mut self, collection: Expr, ascending: bool) -> Result<Expr, Diagnostic> {
        let start_span = collection.span();
        let op_token = self.advance(); // consume $^+ or $^-
        let op = if ascending { TokenKind::DollarCaretPlus } else { TokenKind::DollarCaretMinus };
        self.refuse_after_operandless(op, op_token.span.start.line)?;
        let span = start_span.to(&op_token.span);
        let sort_expr = CollectionSortExpr::new(Box::new(collection), ascending, None, span);
        if ascending {
            Ok(Expr::CollectionSortAsc(sort_expr))
        } else {
            Ok(Expr::CollectionSortDesc(sort_expr))
        }
    }

    /// Parse custom-comparator sort: collection$^ (a, b -> expr).
    /// The lambda fully encodes the ordering — no direction sign needed.
    pub(crate) fn parse_collection_sort_custom(&mut self, collection: Expr) -> Result<Expr, Diagnostic> {
        let start_span = collection.span();
        self.advance(); // consume $^

        // Comparator lambda is required for $^
        if !matches!(self.peek().kind, TokenKind::LParen) {
            return Err(Diagnostic::error("expected comparator lambda after '$^', e.g. $^ (a, b -> a < b)")
                .with_span(self.peek().span));
        }
        let lambda = self.parse_lambda()?;
        let span = start_span.to(&lambda.span());
        let sort_expr = CollectionSortExpr::new(
            Box::new(collection),
            true, // ascending field unused for custom sort
            Some(Box::new(lambda)),
            span,
        );
        Ok(Expr::CollectionSortCustom(sort_expr))
    }
}
