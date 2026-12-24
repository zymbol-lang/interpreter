//! std/text — upper case, lower case and case folding (D-18).
//!
//! The rules live in `zymbol_intrinsics::text`, shared with the VM; this only
//! takes the argument out of its `Value` and puts the answer back.
//!
//! - `upper(s)` and `lower(s)` take a String or a Char and give a String: the
//!   upper case of `'ß'` is `"SS"`, two characters.
//! - `graphemes(s)` takes a String or a Char and gives an Array of Strings, one
//!   extended grapheme cluster each (D-19).
//! - `fold(s)` gives back what it was given — a String for a String, a Char for
//!   a Char — because it maps one code point to one.
//! - `utf8(s)` gives the bytes UTF-8 writes `s` with, one Char 0x00–0xFF each,
//!   and `from_utf8(b)` reads them back (C-2). Bytes that are not UTF-8 are a
//!   soft `##IO`, as `io::read` gives for the same file; a Char past 0xFF is no
//!   byte, a `##Range`.
//!
//! Names are the international (English) forms; a project wanting localized
//! names re-exports them through the i18n three-layer pattern (I18N.md).

use crate::{ErrorValue, FunctionDef, Result, RuntimeError, Value};
use std::collections::HashMap;
use std::rc::Rc;
use zymbol_intrinsics::{bytes, text};
use zymbol_span::Span;

/// The message of an argument that is not text. It names the type, never the
/// value, and says "type", so the error is a `##Type` (GLB-033, GLB-010).
pub(crate) fn wrong_type(fname: &str, got: &str) -> String {
    format!("text::{fname}: argument type must be String or Char, got {got}")
}

fn err(fname: &str, args: &[Value], span: Span) -> RuntimeError {
    let got = args.first().map(|v| v.type_label()).unwrap_or_else(|| "nothing".to_string());
    RuntimeError::Generic { message: wrong_type(fname, &got), span }
}

fn text_upper(args: Vec<Value>, span: Span) -> Result<Value> {
    match args.first() {
        Some(Value::String(s)) => Ok(Value::String(text::upper(s).into())),
        Some(Value::Char(c)) => Ok(Value::String(text::upper_char(*c).into())),
        _ => Err(err("upper", &args, span)),
    }
}

fn text_lower(args: Vec<Value>, span: Span) -> Result<Value> {
    match args.first() {
        Some(Value::String(s)) => Ok(Value::String(text::lower(s).into())),
        Some(Value::Char(c)) => Ok(Value::String(text::lower_char(*c).into())),
        _ => Err(err("lower", &args, span)),
    }
}

/// `graphemes(s)`: an Array of Strings, one cluster each (D-19).
fn text_graphemes(args: Vec<Value>, span: Span) -> Result<Value> {
    let parts: Vec<Value> = match args.first() {
        Some(Value::String(s)) => text::graphemes(s).into_iter().map(|g| Value::String(g.into())).collect(),
        Some(Value::Char(c)) => vec![Value::String(c.to_string().into())],
        _ => return Err(err("graphemes", &args, span)),
    };
    Ok(Value::array(parts))
}

fn text_fold(args: Vec<Value>, span: Span) -> Result<Value> {
    match args.first() {
        Some(Value::String(s)) => Ok(Value::String(text::fold(s).into())),
        Some(Value::Char(c)) => Ok(Value::Char(text::fold_char(*c))),
        _ => Err(err("fold", &args, span)),
    }
}

/// `utf8(s)`: the bytes of `s` in UTF-8, as a text of bytes (C-2).
fn text_utf8(args: Vec<Value>, span: Span) -> Result<Value> {
    match args.first() {
        Some(Value::String(s)) => Ok(Value::String(bytes::utf8_of(s).into())),
        Some(Value::Char(c)) => Ok(Value::String(bytes::utf8_of(&c.to_string()).into())),
        _ => Err(err("utf8", &args, span)),
    }
}

/// `from_utf8(b)`: the text a text of bytes encodes in UTF-8 (C-2).
fn text_from_utf8(args: Vec<Value>, span: Span) -> Result<Value> {
    let read = match args.first() {
        Some(Value::String(s)) => bytes::from_utf8(s),
        Some(Value::Char(c)) => bytes::from_utf8(&c.to_string()),
        _ => return Err(err("from_utf8", &args, span)),
    };
    match read {
        Ok(text) => Ok(Value::String(text.into())),
        Err(bytes::FromUtf8Error::Invalid { valid }) => Ok(Value::error(ErrorValue::io(bytes::not_utf8(valid)))),
        Err(bytes::FromUtf8Error::NotAByte(c)) => Err(RuntimeError::Generic {
            message: bytes::not_a_byte_from_utf8(c),
            span,
        }),
    }
}

pub(crate) fn register() -> HashMap<String, Rc<FunctionDef>> {
    let mut m: HashMap<String, Rc<FunctionDef>> = HashMap::new();
    macro_rules! native {
        ($name:literal, $arity:expr, $fn:expr) => {
            m.insert($name.into(), Rc::new(FunctionDef::Native {
                name: $name, arity: $arity, func: $fn,
            }));
        };
    }
    native!("upper", 1, text_upper);
    native!("lower", 1, text_lower);
    native!("fold",  1, text_fold);
    native!("graphemes", 1, text_graphemes);
    native!("utf8", 1, text_utf8);
    native!("from_utf8", 1, text_from_utf8);
    m
}
