//! MATCH expression and pattern matching execution for Zymbol-Lang
//!
//! Handles runtime execution of:
//! - MATCH expression: ?? expr { cases }
//! - MATCH statement: ?? expr { cases } (discards value)
//! - Pattern matching: All pattern types (literals, ranges, lists, guards)

use zymbol_ast::{MatchExpr, Pattern};
use zymbol_common::{BinaryOp, Literal};
use crate::{Interpreter, Result, RuntimeError, Value};
use std::io::Write;

/// B7: Convert a literal directly to a Value without going through eval_expr.
/// Used for fast path in Pattern::Range when bounds are compile-time constants.
#[inline(always)]
fn literal_to_value(lit: &Literal) -> Value {
    match lit {
        Literal::String(s) | Literal::InterpolatedString(s) => Value::String(s.replace('\x01', "{").replace('\x02', "}").into()),
        Literal::Int(n)    => Value::Int(*n),
        Literal::Float(f)  => Value::Float(*f),
        Literal::Char(c)   => Value::Char(*c),
        Literal::Bool(b)   => Value::Bool(*b),
        Literal::Unit      => Value::Unit,
    }
}

impl<W: Write> Interpreter<W> {
    /// Execute match statement: ?? expr { cases } (discards return value)
    pub(crate) fn execute_match_statement(&mut self, match_expr: &MatchExpr) -> Result<()> {
        // A match whose arms give values, used as a statement, is warned about
        // by the semantic analyzer, before anything runs (GLB-016).
        // Execute match as statement (discard return value)
        self.eval_match(match_expr)?;
        Ok(())
    }

    /// Evaluate a match expression
    pub(crate) fn eval_match(&mut self, match_expr: &MatchExpr) -> Result<Value> {
        // Evaluate the scrutinee (the value being matched)
        let scrutinee_value = self.eval_expr(&match_expr.scrutinee)?;

        // Try each case in order
        for case in &match_expr.cases {
            // Check if pattern matches
            if let Some(matched) = self.pattern_matches(&case.pattern, &scrutinee_value)? {
                if matched {
                    // `##Kind(m) =>` puts the error's message in `m` as `m = …`
                    // would: a visible `m` is assigned (no shadowing, MEM-7),
                    // and a new one lives in the arm's scope, which closes on
                    // every way out.
                    let bound = case.pattern.bound_name();
                    if let (Some(name), Value::Error(e)) = (bound, &scrutinee_value) {
                        self.push_scope();
                        self.set_variable(name, Value::String(e.message.clone().into()));
                    }
                    let outcome = self.eval_match_arm(case);
                    if bound.is_some() {
                        self.pop_scope();
                    }
                    return outcome;
                }
            }
        }

        // No pattern matched
        Err(RuntimeError::Generic {
            message: "no pattern matched in match expression".to_string(),
            span: match_expr.span,
        })
    }

    /// The arm's value, or Unit, after its optional block has run.
    fn eval_match_arm(&mut self, case: &zymbol_ast::MatchCase) -> Result<Value> {
        let result = if let Some(ref value_expr) = case.value {
            self.eval_expr(value_expr)?
        } else {
            Value::Unit
        };
        if let Some(ref block) = case.block {
            self.execute_block(block)?;
            // A `<~`, `@!` or `@>` in the block leaves the expression the `??`
            // is part of, as it leaves the `??` written as a statement (GLB-107).
            if self.is_control_flow_pending() {
                return Err(RuntimeError::Unwind);
            }
        }
        Ok(result)
    }

    /// Check if a pattern matches a value
    /// Returns Some(true) if matched, Some(false) if not matched (but guard failed), None if pattern doesn't match
    pub(crate) fn pattern_matches(&mut self, pattern: &Pattern, value: &Value) -> Result<Option<bool>> {
        match pattern {
            Pattern::Wildcard(_) => {
                // Wildcard matches everything
                Ok(Some(true))
            }
            // An error of this kind; any other value, or another kind, does not.
            Pattern::ErrorKind(kind, _, _) => match value {
                Value::Error(e) if e.error_type == *kind => Ok(Some(true)),
                _ => Ok(None),
            },
            Pattern::Literal(lit, _) => {
                // Check if literal equals value
                let pattern_value = match lit {
                    Literal::String(s) | Literal::InterpolatedString(s) => Value::String(s.replace('\x01', "{").replace('\x02', "}").into()),
                    Literal::Int(n) => Value::Int(*n),
                    Literal::Float(f) => Value::Float(*f),
                    Literal::Char(c) => Value::Char(*c),
                    Literal::Bool(b) => Value::Bool(*b),
                    Literal::Unit => Value::Unit,
                };

                if self.values_equal(&pattern_value, value) {
                    Ok(Some(true))
                } else {
                    Ok(None)
                }
            }
            Pattern::Range(start_expr, end_expr, span) => {
                // B7: fast path for constant literal bounds (most common case).
                // Avoids 37-arm eval_expr dispatch when bounds are compile-time constants.
                use zymbol_ast::Expr;
                let start_val = match start_expr.as_ref() {
                    Expr::Literal(lit) => literal_to_value(&lit.value),
                    other => self.eval_expr(other)?,
                };
                let end_val = match end_expr.as_ref() {
                    Expr::Literal(lit) => literal_to_value(&lit.value),
                    other => self.eval_expr(other)?,
                };

                // Check if value is within range [start, end] inclusive
                let in_range = match (value, &start_val, &end_val) {
                    (Value::Int(v), Value::Int(s), Value::Int(e)) => v >= s && v <= e,
                    (Value::Char(v), Value::Char(s), Value::Char(e)) => v >= s && v <= e,
                    _ => {
                        return Err(RuntimeError::Generic {
                            message: "range pattern type mismatch".to_string(),
                            span: *span,
                        });
                    }
                };

                if in_range {
                    Ok(Some(true))
                } else {
                    Ok(None)
                }
            }
            Pattern::List(patterns, _span) => {
                match value {
                    Value::Array(arr) => {
                        // Structural match: element-by-element
                        if patterns.len() != arr.len() {
                            return Ok(None);
                        }
                        for (pattern, val) in patterns.iter().zip(arr.iter()) {
                            if let Some(matched) = self.pattern_matches(pattern, val)? {
                                if !matched {
                                    return Ok(None);
                                }
                            } else {
                                return Ok(None);
                            }
                        }
                        Ok(Some(true))
                    }
                    _ => {
                        // Containment check: scalar ∈ [p1, p2, ...]
                        for pat in patterns {
                            if let Some(true) = self.pattern_matches(pat, value)? {
                                return Ok(Some(true));
                            }
                        }
                        Ok(None)
                    }
                }
            }
            Pattern::Comparison(op, rhs_expr, span) => {
                let rhs = self.eval_expr(rhs_expr)?;
                let result = match op {
                    BinaryOp::Lt  => self.compare_values(value, &rhs, |a, b| a < b, |a, b| a < b, op)?,
                    BinaryOp::Gt  => self.compare_values(value, &rhs, |a, b| a > b, |a, b| a > b, op)?,
                    BinaryOp::Le  => self.compare_values(value, &rhs, |a, b| a <= b, |a, b| a <= b, op)?,
                    BinaryOp::Ge  => self.compare_values(value, &rhs, |a, b| a >= b, |a, b| a >= b, op)?,
                    BinaryOp::Eq  => Value::Bool(self.values_equal(value, &rhs)),
                    BinaryOp::Neq => Value::Bool(!self.values_equal(value, &rhs)),
                    _ => return Err(RuntimeError::Generic {
                        message: format!("unsupported operator in comparison pattern: {:?}", op),
                        span: *span,
                    }),
                };
                match result {
                    Value::Bool(true)  => Ok(Some(true)),
                    Value::Bool(false) => Ok(None),
                    _ => Err(RuntimeError::Generic {
                        message: "comparison pattern did not produce a boolean".to_string(),
                        span: *span,
                    }),
                }
            }
            Pattern::Ident(name, span) => {
                // A named function is a value like any other, and a pattern
                // that names one compares by identity, as `==` does (GLB-125).
                // Only the variables were looked up here, so `f =>` failed for
                // a function in plain view while `h = f` … `h =>` matched.
                let named_function = match self.get_variable(name) {
                    Some(_) => None,
                    None => self.functions.borrow().get(name)
                        .map(|def| Value::function(self.func_def_to_value(def))),
                };
                if let Some(function) = named_function {
                    return Ok(if self.values_equal(value, &function) { Some(true) } else { None });
                }
                match self.get_variable(name) {
                    Some(var_val) => {
                        let var_val = var_val.clone();
                        match &var_val {
                            Value::Array(arr) => {
                                // Containment: scalar ∈ array variable
                                for elem in arr.iter() {
                                    if self.values_equal(value, elem) {
                                        return Ok(Some(true));
                                    }
                                }
                                Ok(None)
                            }
                            _ => {
                                // Scalar equality
                                if self.values_equal(value, &var_val) {
                                    Ok(Some(true))
                                } else {
                                    Ok(None)
                                }
                            }
                        }
                    }
                    None => Err(RuntimeError::Generic {
                        message: format!("undefined variable '{}' in match pattern", name),
                        span: *span,
                    }),
                }
            }
            Pattern::Or(alternatives, _) => {
                // Alternatives are tested left to right; first match wins
                for alt in alternatives {
                    if let Some(true) = self.pattern_matches(alt, value)? {
                        return Ok(Some(true));
                    }
                }
                Ok(None)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::Interpreter;
    use zymbol_lexer::Lexer;
    use zymbol_parser::Parser;
    use zymbol_span::FileId;

    fn run(source: &str) -> String {
        let mut output = Vec::new();
        let lexer = Lexer::new(source, FileId(0));
        let (tokens, lex_diagnostics) = lexer.tokenize();
        assert!(lex_diagnostics.is_empty(), "Lexer errors: {:?}", lex_diagnostics);
        let parser = Parser::new(tokens);
        let program = parser.parse().expect("Parse error");
        let mut interpreter = Interpreter::with_output(&mut output);
        interpreter.execute(&program).expect("Runtime error");
        String::from_utf8(output).expect("Invalid UTF-8")
    }

    #[test]
    fn test_execution_only_match() {
        let code = r#"
score = 95
?? score {
    90..100 => { >> "A" ¶ }
    80..89 => { >> "B" ¶ }
    _ => { >> "F" ¶ }
}
"#;
        let output = run(code);
        assert_eq!(output, "A\n");
    }

    #[test]
    fn test_execution_only_match_wildcard() {
        let code = r#"
score = 50
?? score {
    90..100 => { >> "Excellent" ¶ }
    _ => { >> "Need improvement" ¶ }
}
"#;
        let output = run(code);
        assert_eq!(output, "Need improvement\n");
    }

    #[test]
    fn test_execution_only_match_multiple_statements() {
        let code = r#"
status = "PROCESSING"
?? status {
    "PENDING" => { >> "Waiting" ¶ }
    "PROCESSING" => {
        >> "Processing order" ¶
        >> "Updating inventory" ¶
    }
    _ => { >> "Unknown" ¶ }
}
"#;
        let output = run(code);
        assert_eq!(output, "Processing order\nUpdating inventory\n");
    }

    #[test]
    fn test_mixed_match_value_and_execution() {
        let code = r#"
score = 95
grade = ?? score {
    90..100 => 'A' { >> "Excellent!" ¶ }
    80..89 => 'B'
    _ => 'F'
}
>> grade ¶
"#;
        let output = run(code);
        assert_eq!(output, "Excellent!\nA\n");
    }

    #[test]
    fn test_match_as_statement_discards_return() {
        let code = r#"
x = 10
?? x {
    10 => "ten"
    20 => "twenty"
    _ => "other"
}
>> "done" ¶
"#;
        let output = run(code);
        assert_eq!(output, "done\n");
    }
}
