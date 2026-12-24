//! std/mem — the memory a program has, read live (D-35,
//! `zymbol-design/MEMORY_LIMITS.md` M-5).
//!
//!   available()  → Int, bytes the system can still give this program
//!   reserve()    → Int, bytes the system is never to be left without
//!   used()       → Int, bytes this program occupies (its resident set)
//!   total()      → Int, bytes there are
//!
//! The numbers are the ones the memory guard decides with
//! (`zymbol_common::memory`), so a program that reads them decides with what it
//! will be stopped by. When the system cannot be read, each one is a soft
//! `##IO`.

use crate::{ErrorValue, FunctionDef, Result, Value};
use std::collections::HashMap;
use std::rc::Rc;
use zymbol_span::Span;

fn call(name: &str) -> Result<Value> {
    Ok(match zymbol_common::memory::std_call(name) {
        Some(Ok(n)) => Value::Int(n),
        Some(Err(message)) => Value::error(ErrorValue::io(message)),
        None => unreachable!("std/mem registers only its own names"),
    })
}

fn mem_available(_args: Vec<Value>, _span: Span) -> Result<Value> { call("available") }
fn mem_reserve(_args: Vec<Value>, _span: Span) -> Result<Value> { call("reserve") }
fn mem_used(_args: Vec<Value>, _span: Span) -> Result<Value> { call("used") }
fn mem_total(_args: Vec<Value>, _span: Span) -> Result<Value> { call("total") }

pub(crate) fn register() -> HashMap<String, Rc<FunctionDef>> {
    let mut m: HashMap<String, Rc<FunctionDef>> = HashMap::new();

    macro_rules! native {
        ($name:literal, $arity:expr, $fn:expr) => {
            m.insert($name.into(), Rc::new(FunctionDef::Native {
                name: $name, arity: $arity, func: $fn,
            }));
        };
    }

    native!("available", 0, mem_available);
    native!("reserve",   0, mem_reserve);
    native!("used",      0, mem_used);
    native!("total",     0, mem_total);

    m
}
