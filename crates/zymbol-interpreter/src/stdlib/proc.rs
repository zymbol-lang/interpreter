//! std/proc — starting another program and talking to it while it runs
//! (`zymbol-design/PROCESSES.md`).
//!
//!   start(name, cmd, args)  → Unit
//!   write(name, bytes)      → Unit
//!   read(name, ms)          → bytes; "" when nothing came within `ms`
//!   read_err(name, ms)      → the same, from its error output
//!   close_input(name)       → Unit
//!   wait(name, ms)          → Int, its exit status; ##_ while it runs
//!   stop(name)              → Unit
//!
//! What it does and every message live in `zymbol_common::proc`, shared with
//! the VM. What fails outside the program is a soft `##IO`.

use crate::{ErrorValue, FunctionDef, Result, RuntimeError, Value};
use std::collections::HashMap;
use std::rc::Rc;
use zymbol_common::proc::{self, Answer, Arg, Failure};
use zymbol_span::Span;

fn call(name: &str, args: Vec<Value>, span: Span) -> Result<Value> {
    let args = args
        .iter()
        .map(|v| match v {
            Value::String(s) => Arg::Text(s.to_string()),
            Value::Int(n) => Arg::Int(*n),
            Value::Array(items) => items
                .iter()
                .map(|v| match v {
                    Value::String(s) => Some(s.to_string()),
                    Value::Char(c) => Some(c.to_string()),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()
                .map_or(Arg::Other, Arg::Texts),
            _ => Arg::Other,
        })
        .collect();
    match proc::call(name, args) {
        Ok(Answer::Unit) => Ok(Value::Unit),
        Ok(Answer::Int(n)) => Ok(Value::Int(n)),
        Ok(Answer::Bytes(s)) => Ok(Value::String(s.into())),
        Err(Failure::Io(message)) => Ok(Value::error(ErrorValue::io(message))),
        Err(Failure::Hard(message)) => Err(RuntimeError::Generic { message, span }),
    }
}

macro_rules! natives {
    ($($name:literal => $fn:ident),* $(,)?) => {
        $(fn $fn(args: Vec<Value>, span: Span) -> Result<Value> { call($name, args, span) })*
        pub(crate) fn register() -> HashMap<String, Rc<FunctionDef>> {
            let mut m: HashMap<String, Rc<FunctionDef>> = HashMap::new();
            $(
                let arity = proc::FUNCTIONS.iter().find(|(n, _)| *n == $name).map_or(1, |(_, a)| *a);
                m.insert($name.into(), Rc::new(FunctionDef::Native { name: $name, arity, func: $fn }));
            )*
            m
        }
    };
}

natives! {
    "start" => proc_start,
    "write" => proc_write,
    "read" => proc_read,
    "read_err" => proc_read_err,
    "close_input" => proc_close_input,
    "wait" => proc_wait,
    "stop" => proc_stop,
}
