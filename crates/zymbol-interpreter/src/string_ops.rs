//! String operation evaluation for Zymbol-Lang
//!
//! Handles runtime execution of string-specific operators:
//! - $~~ (replace pattern with replacement text)
//! - $/ (split string by delimiter)
//!
//! Note: $?? is now CollectionFindAllExpr (eval_collection_find_all in collection_ops.rs).
//! $++ and old $-- are retired in v0.0.2.

use zymbol_ast::{ConcatBuildExpr, StringRepeatExpr, StringReplaceExpr, StringSplitExpr};
use crate::{Interpreter, Result, RuntimeError, Value};
use std::io::Write;

impl<W: Write> Interpreter<W> {
    /// Evaluate string repeat operator: string$* n → string repeated n times
    pub(crate) fn eval_string_repeat(&mut self, op: &StringRepeatExpr) -> Result<Value> {
        let string_val = self.eval_expr(&op.string)?;
        let count_val  = self.eval_expr(&op.count)?;
        let s = match &string_val {
            Value::String(s) => s.clone(),
            Value::Char(c)   => c.to_string().into(),
            // `##Type`, declared: the words of the message name no type, so the
            // word-based classifier answered `##_` and `:! ##Type` caught it in
            // the VM and not here (found with D-27).
            _ => return Err(RuntimeError::kinded(
                "Type",
                format!("$* requires a string or char, got {}", string_val.type_label()),
                op.span,
            )),
        };
        let n = match count_val {
            Value::Int(n) if n >= 0 => n as usize,
            Value::Int(n) => return Err(RuntimeError::kinded(
                "Index",
                format!("$* repetition count must be non-negative, got {}", n),
                op.span,
            )),
            other => return Err(RuntimeError::kinded(
                "Type",
                format!("$* repetition count must be an integer, got {}", other.type_label()),
                op.span,
            )),
        };
        // The size is known before anything is built: a count that would
        // leave the system under its reserve is a `##Memory`, not an abort
        // (D-35). `s.len() * n` past usize is past any memory too.
        if let Err(message) = zymbol_common::memory::admit(s.len().saturating_mul(n)) {
            return Err(RuntimeError::kinded("Memory", message, op.span));
        }
        Ok(Value::String(s.repeat(n).into()))
    }

    /// Evaluate string replace operator: string$~~[pattern:replacement] or string$~~[pattern:replacement:count]
    /// Replaces pattern with replacement text
    /// - If count not provided or is 0, replaces all occurrences
    /// - If count is N, replaces first N occurrences
    pub(crate) fn eval_string_replace(&mut self, op: &StringReplaceExpr) -> Result<Value> {
        let string_value = self.eval_expr(&op.string)?;
        let pattern_value = self.eval_expr(&op.pattern)?;
        let replacement_value = self.eval_expr(&op.replacement)?;
        // All four before any is asked what it is, as in every operation.
        let count_value = op.count.as_ref().map(|c| self.eval_expr(c)).transpose()?;

        // Extract string
        let string = match string_value {
            Value::String(ref s) => s.clone(),
            _ => {
                return Err(RuntimeError::kinded(
                    "Type",
                    format!("$~~ requires a string, got {}", string_value.type_label()),
                    op.span,
                ))
            }
        };

        // Extract replacement
        let replacement = match replacement_value {
            Value::String(ref s) => s.clone(),
            _ => {
                return Err(RuntimeError::kinded(
                    "Type",
                    format!("$~~ replacement must be a string, got {}", replacement_value.type_label()),
                    op.span,
                ))
            }
        };

        // Extract optional count
        let max_replacements = if let Some(count_value) = count_value {
            match count_value {
                Value::Int(n) if n < 0 => {
                    return Err(RuntimeError::kinded(
                        "Index",
                        format!("replacement count must be non-negative, got {}", n),
                        op.span,
                    ));
                }
                Value::Int(0) => None, // 0 means replace all
                Value::Int(n) => Some(n as usize),
                _ => {
                    return Err(RuntimeError::kinded(
                        "Type",
                        format!("$~~ count must be an integer, got {}", count_value.type_label()),
                        op.span,
                    ))
                }
            }
        } else {
            None // No count means replace all
        };

        // Pattern can be String or Char
        let pattern = match pattern_value {
            // An empty pattern is refused (GLB-078/079, decided 2026-10-03):
            // where it "occurs" is a choice each host library makes differently.
            Value::String(ref p) if p.is_empty() => {
                return Err(RuntimeError::kinded(
                    "Index",
                    "$~~ pattern must not be empty",
                    op.span,
                ));
            }
            Value::String(ref p) => p.clone(),
            Value::Char(ch) => ch.to_string().into(),
            _ => {
                return Err(RuntimeError::kinded(
                    "Type",
                    format!("$~~ pattern must be a string or char, got {}", pattern_value.type_label()),
                    op.span,
                ))
            }
        };

        // Left to right, never looking again at text already replaced: the
        // first-N form searched from the start each time, so `"hello"$~~["l":"Ll":2]`
        // found the `l` it had just written and gave `heLLllo` (GLB-084).
        let result = match max_replacements {
            Some(max) => string.replacen(pattern.as_str(), &replacement, max),
            None => string.replace(pattern.as_str(), &replacement),
        };

        Ok(Value::String(result.into()))
    }

    /// Evaluate concat-build: base$++ item1 item2 ...
    /// String base → concatenates all items as strings.
    /// Array base → appends all items to the array.
    pub(crate) fn eval_concat_build(&mut self, op: &ConcatBuildExpr) -> Result<Value> {
        let base = self.eval_expr(&op.base)?;
        match base {
            Value::String(mut s) => {
                for item in &op.items {
                    let v = self.eval_expr(item)?;
                    let part = self.value_to_concat_str(&v);
                    s.push_str(&part);
                }
                Ok(Value::String(s))
            }
            Value::Array(mut arr) => {
                for item in &op.items {
                    let v = self.eval_expr(item)?;
                    zymbol_common::count::make_mut(&mut arr).push(v);
                }
                Ok(Value::Array(arr))
            }
            other => {
                for item in &op.items {
                    self.eval_expr(item)?;
                }
                Err(RuntimeError::kinded(
                    "Type",
                    format!("$++ requires a string or array as base, got {}", other.type_label()),
                    op.span,
                ))
            }
        }
    }

    /// Evaluate string split: string$/ delimiter → Array(String)
    pub(crate) fn eval_string_split(&mut self, op: &StringSplitExpr) -> Result<Value> {
        let string_value = self.eval_expr(&op.string)?;
        let delimiter_value = self.eval_expr(&op.delimiter)?;

        let string = match string_value {
            Value::String(s) => s,
            _ => return Err(RuntimeError::kinded(
                "Type",
                format!("$/ requires a string on the left, got {}", string_value.type_label()),
                op.span,
            )),
        };

        // One operation that can build millions of values: it looks for the
        // `##Memory` the allocator left pending as it goes, and gives up with
        // it (D-35) — the loop and the call where the engine raises one come
        // only after it.
        let collect = |parts: &mut dyn Iterator<Item = &str>| -> Result<Vec<Value>> {
            let mut out = Vec::new();
            for p in parts {
                out.push(Value::String(p.to_string().into()));
                zymbol_common::memory::within(out.len())
                    .map_err(|message| RuntimeError::Generic { message, span: op.span })?;
            }
            Ok(out)
        };
        let parts: Vec<Value> = match delimiter_value {
            Value::Char(c) => collect(&mut string.split(c))?,
            Value::String(ref s) if s.is_empty() => return Err(RuntimeError::kinded(
                "Index",
                "$/ delimiter must not be empty",
                op.span,
            )),
            Value::String(ref s) => collect(&mut string.split(s.as_str()))?,
            _ => return Err(RuntimeError::kinded(
                "Type",
                format!("$/ delimiter must be a char or string, got {}", delimiter_value.type_label()),
                op.span,
            )),
        };

        Ok(Value::array(parts))
    }
}
