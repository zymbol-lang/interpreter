//! Safety gate — verifies that formatted output is equivalent to the original
//! source before it is returned to the caller.
//!
//! The formatter's contract (FORMATTER_RULES.md §2.1) is that it never adds,
//! removes, or reorders tokens that carry meaning. This module enforces that
//! contract mechanically, so a formatter bug produces a clean error instead of
//! corrupted output:
//!
//! - **G1 — token equivalence**: the token streams of original and formatted
//!   source must be identical after dropping trivia (physical newlines,
//!   semicolons, EOF). Line breaks and `;` are legitimate layout
//!   changes; everything else is not.
//! - **G2 — reparse**: the formatted output must parse without errors.
//! - **G3 — statement shape**: the statement trees of original and formatted
//!   source must have the same pre-order (depth, variant) sequence. This
//!   closes the G1 blind spot opened by skipping newline/semicolon tokens
//!   (e.g. a juxtaposition concatenation split across lines parses as two
//!   statements with the same token stream).
//! - **G4 — comments**: each one is there, and between the same two tokens.

use std::mem::{discriminant, Discriminant};

use zymbol_ast::{Block, Program, Statement};
use zymbol_lexer::{Lexer, Token, TokenKind};
use zymbol_parser::Parser;
use zymbol_span::FileId;

/// Verify that `formatted` is token- and shape-equivalent to the original.
///
/// `original_program` is the AST already parsed by the formatter pipeline,
/// reused here to avoid a second parse of the original source.
pub fn verify(
    original_src: &str,
    original_program: &Program,
    formatted: &str,
) -> Result<(), String> {
    // G1 — the same tokens, and G4 — the same comments, each between the same two
    let original = pieces(original_src)
        .map_err(|e| format!("internal: original source stopped lexing: {e}"))?;
    let result = pieces(formatted)
        .map_err(|e| format!("formatted output no longer lexes: {e}"))?;
    let code = |all: &[Piece]| -> Vec<TokenKind> {
        all.iter().filter_map(|p| if let Piece::Code(k) = p { Some(k.clone()) } else { None }).collect()
    };
    let (orig_tokens, fmt_tokens) = (code(&original), code(&result));
    if orig_tokens != fmt_tokens {
        let idx = orig_tokens
            .iter()
            .zip(fmt_tokens.iter())
            .position(|(a, b)| a != b)
            .unwrap_or_else(|| orig_tokens.len().min(fmt_tokens.len()));
        let expected = orig_tokens.get(idx).map(describe).unwrap_or_default();
        let got = fmt_tokens.get(idx).map(describe).unwrap_or_default();
        return Err(format!(
            "token stream changed at token #{idx}: source has {expected:?}, formatted output has {got:?} \
             (the file uses syntax the formatter cannot yet reprint faithfully; file left unchanged)"
        ));
    }
    if original != result {
        let moved = original.iter().zip(&result).find(|(a, b)| a != b).map(|(a, b)| match (a, b) {
            (Piece::Comment(c), _) | (_, Piece::Comment(c)) => c.as_str(),
            _ => "",
        });
        return Err(format!(
            "a comment moved or changed: {:?} (file left unchanged)",
            moved.unwrap_or_default()
        ));
    }

    // G2 — reparse
    let lexer = Lexer::new(formatted, FileId(0));
    let (tokens, lex_errors) = lexer.tokenize();
    if !lex_errors.is_empty() {
        return Err(format!(
            "formatted output no longer lexes: {}",
            lex_errors[0].message
        ));
    }
    let formatted_program = Parser::new(tokens)
        .parse()
        .map_err(|errs| format!("formatted output no longer parses: {}", errs[0].message))?;

    // G3 — statement shape equivalence
    let orig_shape = program_shape(original_program);
    let fmt_shape = program_shape(&formatted_program);
    if orig_shape != fmt_shape {
        return Err(format!(
            "statement structure changed: source has {} statements, formatted output has {} \
             (file left unchanged)",
            orig_shape.len(),
            fmt_shape.len()
        ));
    }

    Ok(())
}

/// What the formatter keeps, in order.
#[derive(PartialEq)]
enum Piece {
    Code(TokenKind),
    /// Without the margin of its lines, which is layout (§9.3).
    Comment(String),
}

/// Lex `src` into what must survive.
///
/// Note: `TokenKind::Newline` is the *semantic* `¶` token (physical line
/// breaks never become tokens), so it must NOT be filtered — dropping a `¶`
/// changes program output. Only `;` separators and EOF are layout.
fn pieces(src: &str) -> Result<Vec<Piece>, String> {
    let lexer = Lexer::new(src, FileId(0));
    let (tokens, errors) = lexer.tokenize();
    if !errors.is_empty() {
        return Err(errors[0].message.clone());
    }
    let comment = |mark: &str, text: &str| {
        Piece::Comment(mark.to_string() + &text.split('\n').map(str::trim_start).collect::<Vec<_>>().join("\n"))
    };
    Ok(tokens
        .into_iter()
        .filter(|t| !matches!(t.kind, TokenKind::Semicolon | TokenKind::Eof))
        .map(|t| match t.kind {
            TokenKind::LineComment(c) => comment("//", &c),
            TokenKind::BlockComment(c) => comment("/*", &c),
            code => Piece::Code(code),
        })
        .collect())
}

/// Write every token the way the source spells it.
///
/// A token carries its value, and several spellings share one: a name is known
/// by its NFC (D-20), so `й` written as `и` + U+0306 comes out of the AST
/// composed, and the `२` of `#.२|x|` comes out `2`. The program is the same
/// either way, but the formatter does not rewrite what was written (the rule L47
/// set for literals, decided again for names on 2026-11-23).
///
/// `formatted` has no comments yet. Its tokens pair up one to one with the
/// source's; when they do not, `verify` says so afterwards.
pub(crate) fn restore_spellings(source: &str, tokens: &[Token], formatted: String) -> String {
    let code = |t: &&Token| {
        !matches!(
            t.kind,
            TokenKind::LineComment(_) | TokenKind::BlockComment(_) | TokenKind::Semicolon | TokenKind::Eof
        )
    };
    let (printed, _) = Lexer::new(&formatted, FileId(0)).tokenize();
    if tokens.iter().filter(code).count() != printed.iter().filter(code).count() {
        return formatted;
    }
    let mut out = String::with_capacity(formatted.len());
    let mut at = 0;
    for (a, b) in tokens.iter().filter(code).zip(printed.iter().filter(code)) {
        let (from, to) = (b.span.start.byte_offset as usize, b.span.end.byte_offset as usize);
        let written = source.get(a.span.start.byte_offset as usize..a.span.end.byte_offset as usize);
        if let (Some(written), Some(now)) = (written, formatted.get(from..to)) {
            if a.kind == b.kind && written != now && from >= at {
                out.push_str(&formatted[at..from]);
                out.push_str(written);
                at = to;
            }
        }
    }
    out.push_str(&formatted[at..]);
    out
}

fn describe(kind: &TokenKind) -> String {
    format!("{kind:?}")
}

/// Pre-order (depth, variant) sequence of every statement in the program,
/// recursing into all block-bearing statements.
fn program_shape(program: &Program) -> Vec<(usize, Discriminant<Statement>)> {
    let mut out = Vec::new();
    for stmt in &program.statements {
        collect_statement(stmt, 0, &mut out);
    }
    out
}

fn collect_block(block: &Block, depth: usize, out: &mut Vec<(usize, Discriminant<Statement>)>) {
    for stmt in &block.statements {
        collect_statement(stmt, depth, out);
    }
}

fn collect_statement(
    stmt: &Statement,
    depth: usize,
    out: &mut Vec<(usize, Discriminant<Statement>)>,
) {
    out.push((depth, discriminant(stmt)));
    let d = depth + 1;
    match stmt {
        Statement::If(i) => {
            collect_block(&i.then_block, d, out);
            for branch in &i.else_if_branches {
                collect_block(&branch.block, d, out);
            }
            if let Some(else_block) = &i.else_block {
                collect_block(else_block, d, out);
            }
        }
        Statement::Loop(l) => collect_block(&l.body, d, out),
        Statement::Try(t) => {
            collect_block(&t.try_block, d, out);
            for clause in &t.catch_clauses {
                collect_block(&clause.block, d, out);
            }
            if let Some(finally) = &t.finally_clause {
                collect_block(&finally.block, d, out);
            }
        }
        Statement::FunctionDecl(f) => collect_block(&f.body, d, out),
        Statement::Match(m) => {
            for case in &m.cases {
                if let Some(block) = &case.block {
                    collect_block(block, d, out);
                }
            }
        }
        Statement::TuiBlock(t) => collect_block(&t.body, d, out),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use crate::format;
    use crate::FormatError;

    #[test]
    fn names_keep_their_spelling() {
        // D-20: the AST holds `й` composed; the formatter writes each name the
        // way the source spells it, decomposed or not, label and hot name too.
        let src = "\u{438}\u{306} = 2\n>> \u{439} \u{b6}\n@:\u{435}\u{308} i:1..2 {\n    \u{451}\u{b0} = i\n    @:\u{451}!\n}\n";
        let out = format(src).expect("formats");
        assert_eq!(out, src);
    }

    /// Until the corresponding fidelity fixes land, each known mutation bug
    /// class must FAIL CLOSED (SafetyGate error) instead of corrupting output.
    /// As phases 2-3 of the formatter redesign land, flip each of these to an
    /// `assert_eq!` on correct output.
    fn assert_gated(src: &str) {
        match format(src) {
            Err(FormatError::SafetyGate(_)) => {}
            Ok(out) => {
                // Reaching Ok means the gate found the output equivalent —
                // only acceptable if the formatter now reprints faithfully.
                let again = format(&out).expect("idempotent reformat");
                assert_eq!(out, again, "gate passed but output is not idempotent");
            }
            Err(e) => panic!("expected SafetyGate or faithful output, got: {e}"),
        }
    }

    #[test]
    fn gate_hot_def_compound() {
        // `°` marker + `+=` desugar must not silently become `total = total + 10`
        assert_gated("total° += 10\n>> total ¶\n");
    }

    #[test]
    fn gate_increment() {
        assert_gated("x = 1\nx++\n>> x ¶\n");
    }

    #[test]
    fn gate_typed_input_cast() {
        assert_gated("<< ###(3) \"code:\" c\n>> c ¶\n");
    }

    #[test]
    fn gate_parens_in_output() {
        assert_gated("a = 1\nb = 2\n>> (a + b) ¶\n");
    }

    #[test]
    fn gate_mutable_param_suffix() {
        assert_gated("f(num~) {\n    num = num + 1\n    <~ num\n}\n>> f(1) ¶\n");
    }

    #[test]
    fn gate_chained_output() {
        assert_gated(">> \"a: \" >> 1 ¶\n");
    }

    #[test]
    fn gate_accepts_clean_file() {
        let src = "x = 5\n>> x ¶\n";
        let out = format(src).expect("clean file must format");
        assert_eq!(out, format(&out).expect("idempotent"));
    }
}
