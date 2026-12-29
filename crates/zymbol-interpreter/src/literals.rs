//! Literal evaluation for Zymbol-Lang
//!
//! Handles runtime evaluation of literal values:
//! - Strings, numbers, chars, booleans

use std::io::Write;
use zymbol_ast::LiteralExpr;
use zymbol_common::Literal;
use zymbol_span::Span;

use crate::{Interpreter, Result, RuntimeError, Value};

impl<W: Write> Interpreter<W> {
    /// Evaluate a literal expression
    pub(crate) fn eval_literal(&mut self, lit: &LiteralExpr) -> Result<Value> {
        Ok(match &lit.value {
            // Plain string — never interpolated; sentinels → literal braces
            Literal::String(s) => Value::String(s.replace('\x01', "{").replace('\x02', "}").into()),
            // Interpolated string — resolve {var} at runtime, then restore escaped braces
            Literal::InterpolatedString(s) => {
                Value::String(self.interpolate_string(s, &lit.span)?.replace('\x01', "{").replace('\x02', "}").into())
            }
            // `##_` — the absence of a value, written.
            Literal::Unit => Value::Unit,
            Literal::Int(n) => Value::Int(*n),
            Literal::Float(f) => Value::Float(*f),
            Literal::Char(c) => Value::Char(*c),
            Literal::Bool(b) => Value::Bool(*b),
        })
    }

    /// Expand `{var}` placeholders in a string using the current scope.
    fn interpolate_string(&mut self, s: &str, span: &Span) -> Result<String> {
        let mut result = String::with_capacity(s.len());
        for piece in self.interpolation_pieces(s, span)? {
            match piece {
                Piece::Text(t) => result.push_str(&t),
                Piece::Value(v) => result.push_str(&self.format_value(&v)),
            }
        }
        Ok(result)
    }

    /// The pieces of an interpolated string: the text as written, and the value of
    /// each `{var}`. `<\ \>` needs them apart — the text is the command and each
    /// value one quoted word (G2) — and everything else joins them.
    pub(crate) fn interpolation_pieces(&mut self, s: &str, span: &Span) -> Result<Vec<Piece>> {
        let mut pieces = Vec::new();
        let mut result = String::with_capacity(s.len());
        let chars: Vec<char> = s.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            if chars[i] == '{' {
                // Find closing '}'
                let start = i + 1;
                let mut end = start;
                while end < chars.len() && chars[end] != '}' {
                    end += 1;
                }
                if end < chars.len() {
                    let var_name: String = chars[start..end].iter().collect();
                    // A name destroyed with `\` is refused here as it is when
                    // read on its own; it used to stay in the text as `{x}`
                    // (GLB-025).
                    if self.dead_variables.contains_key(&var_name) || self.is_dead_module_state(&var_name) {
                        self.check_variable_alive(&var_name, span)?;
                    }
                    // A variable, or a named function read as a value — what
                    // `var_name` alone evaluates to (GLB-018 H: `{f}` printed
                    // itself here while `>> f` printed <funct/1>).
                    let maybe_value = self.get_variable(&var_name).cloned()
                        .or_else(|| self.functions.borrow().get(&var_name)
                            .map(|def| Value::function(self.func_def_to_value(def))));
                    if let Some(value) = maybe_value {
                        if !result.is_empty() {
                            pieces.push(Piece::Text(std::mem::take(&mut result)));
                        }
                        pieces.push(Piece::Value(value));
                    } else {
                        // Auto-free is invisible by design: a missing variable
                        // that the last-use schedule destroyed means the
                        // analyzer missed this interpolation — fail loudly
                        // instead of silently printing the literal `{var}`.
                        if self.auto_dead_variables.contains(&var_name) {
                            return Err(RuntimeError::Generic {
                                message: format!(
                                    "internal: use of '{}' after auto-destruction (string interpolation) — this is a bug in the last-use analyzer, please report it",
                                    var_name
                                ),
                                span: *span,
                            });
                        }
                        // The analyzer refuses a name nothing defines, so this
                        // one has no value YET — a `°x` whose loop has not run.
                        // What `x` alone says; it printed `{x}` (GLB-189).
                        return Err(RuntimeError::Generic {
                            message: format!(
                                "'{0}' is undefined — did you mean '{0}°' (hot definition)?",
                                var_name
                            ),
                            span: *span,
                        });
                    }
                    i = end + 1;
                } else {
                    // No closing brace: emit as literal
                    result.push('{');
                    i += 1;
                }
            } else {
                result.push(chars[i]);
                i += 1;
            }
        }
        if !result.is_empty() {
            pieces.push(Piece::Text(result));
        }
        Ok(pieces)
    }
}

/// A piece of an interpolated string: `Interpreter::interpolation_pieces`.
pub(crate) enum Piece {
    Text(String),
    Value(Value),
}
