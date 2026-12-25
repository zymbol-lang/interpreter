//! std/proc, std/web and std/net: the modules written once, in
//! `zymbol_common::{proc, web, net}`, for this engine and the register VM.
//!
//! What each function does, its messages and its rules are there. Here the
//! arguments leave their values and the answer becomes one: what fails outside
//! the program is a soft error, and a mistake of the program is raised.

use crate::{ErrorValue, FunctionDef, Result, RuntimeError, Value};
use std::collections::HashMap;
use std::rc::Rc;
use zymbol_common::native::{Answer, Arg, Hard, Outcome};
use zymbol_span::Span;

fn arg(value: Value) -> Arg {
    match value {
        Value::String(s) => Arg::Text(s.to_string()),
        Value::Int(n) => Arg::Int(n),
        Value::Float(f) => Arg::Float(f),
        Value::Array(items) => {
            let text = |v: &Value| match v {
                Value::String(s) => Some(s.to_string()),
                Value::Char(c) => Some(c.to_string()),
                _ => None,
            };
            let pair = |v: &Value| match v {
                Value::Tuple(p) => match p.as_slice() {
                    [Value::String(k), Value::String(v)] => Some((k.to_string(), v.to_string())),
                    _ => None,
                },
                _ => None,
            };
            if let Some(texts) = items.iter().map(text).collect() {
                Arg::Texts(texts)
            } else {
                items.iter().map(pair).collect::<Option<_>>().map_or(Arg::Other, Arg::Pairs)
            }
        }
        Value::NamedTuple(fields) => fields
            .iter()
            .find_map(|(k, v)| match v {
                Value::Int(id) if k == "id" => Some(Arg::Numbered(*id)),
                _ => None,
            })
            .unwrap_or(Arg::Other),
        _ => Arg::Other,
    }
}

fn value(answer: Answer) -> Value {
    match answer {
        Answer::Unit => Value::Unit,
        Answer::Bool(b) => Value::Bool(b),
        Answer::Int(n) => Value::Int(n),
        Answer::Float(f) => Value::Float(f),
        Answer::Text(s) => Value::String(s.into()),
        Answer::Dict(fields) => Value::named_tuple(fields.into_iter().map(|(k, v)| (k, value(v)))),
        Answer::Soft(kind, message) => Value::error(ErrorValue::new(kind, message)),
    }
}

fn finish(outcome: Outcome, span: Span) -> Result<Value> {
    outcome.map(value).map_err(|Hard(message)| RuntimeError::Generic { message, span })
}

/// `std/$module`: each function by its name, with the arity the module gives it.
macro_rules! module {
    ($module:ident, $call:expr, $($name:literal => $f:ident),* $(,)?) => {
        pub(crate) mod $module {
            use super::*;
            $(fn $f(args: Vec<Value>, span: Span) -> Result<Value> {
                finish($call($name, args.into_iter().map(arg).collect()), span)
            })*
            pub(crate) fn register() -> HashMap<String, Rc<FunctionDef>> {
                let mut m: HashMap<String, Rc<FunctionDef>> = HashMap::new();
                $(
                    let arity = zymbol_common::$module::FUNCTIONS
                        .iter()
                        .find(|(n, _)| *n == $name)
                        .map_or(-1, |(_, a)| *a);
                    m.insert($name.into(), Rc::new(FunctionDef::Native { name: $name, arity, func: $f }));
                )*
                m
            }
        }
    };
}

module! { proc, zymbol_common::proc::call,
    "start" => start,
    "write" => write,
    "read" => read,
    "read_err" => read_err,
    "close_input" => close_input,
    "wait" => wait,
    "stop" => stop,
}

module! { web, zymbol_common::web::call,
    "listen" => listen,
    "next" => next,
    "reply" => reply,
    "reply_json" => reply_json,
    "reply_bytes" => reply_bytes,
    "body_bytes" => body_bytes,
    "close" => close,
}

#[cfg(feature = "http")]
fn net_call(name: &str, args: Vec<Arg>) -> Outcome {
    zymbol_common::net::call(name, args, &mut zymbol_common::net::fetch)
}

#[cfg(feature = "http")]
module! { net, net_call,
    "get" => get,
    "post" => post,
    "post_json" => post_json,
    "head" => head,
    "request" => request,
    "request_bytes" => request_bytes,
    "timeout" => timeout,
}
