//! Native stdlib function dispatch for the register VM.
//!
//! Mirrors the implementations in zymbol-interpreter/src/stdlib/, but without
//! the interpreter dependency. Called from CallBuiltin instructions.
//!
//! What needs the system — the clock, the seed of `std/random`, `std/net`,
//! `std/db` — goes through the [`Host`] the VM was given (3.1).

use zymbol_common::num;
use zymbol_common::filepart::{self, Failure};
use std::collections::HashMap;
use std::rc::Rc;
use zymbol_common::Items;

use zymbol_bytecode::builtins as B;

use crate::host::{Host, HttpError, HttpMethod, HttpRequest};
use crate::{Value, ZyStr};

#[inline]
fn as_f64(v: &Value) -> Option<f64> {
    match v {
        Value::Float(x) => Some(*x),
        Value::Int(x)   => Some(*x as f64),
        _               => None,
    }
}

fn type_err(fname: &str, args: &[Value]) -> String {
    // The types in words, joined — as the tree-walker says them since GLB-033.
    let types: Vec<String> = args.iter().map(|v| v.type_label()).collect();
    format!("mat::{}: incompatible argument type(s) {}", fname, types.join(", "))
}

// ── std/math ─────────────────────────────────────────────────────────────────

fn math_sqrt(args: Vec<Value>) -> Result<Value, String> {
    match args.first().and_then(as_f64) {
        Some(x) => Ok(Value::Float(x.sqrt())),
        None    => Err(type_err("sqrt", &args)),
    }
}

fn math_exp(args: Vec<Value>) -> Result<Value, String> {
    match args.first().and_then(as_f64) {
        Some(x) => Ok(Value::Float(x.exp())),
        None    => Err(type_err("exp", &args)),
    }
}

fn math_ln(args: Vec<Value>) -> Result<Value, String> {
    match args.first().and_then(as_f64) {
        Some(x) if x > 0.0 => Ok(Value::Float(x.ln())),
        Some(_) => Err("mat::ln: argument must be positive".into()),
        None    => Err(type_err("ln", &args)),
    }
}

fn math_log(args: Vec<Value>) -> Result<Value, String> {
    match (args.first().and_then(as_f64), args.get(1).and_then(as_f64)) {
        (Some(x), Some(base)) if x > 0.0 && base > 0.0 && base != 1.0 => {
            Ok(Value::Float(x.log(base)))
        }
        (Some(x), None) if x > 0.0 => Ok(Value::Float(x.ln())),
        (Some(_), Some(_)) => Err("mat::log: x and base must be positive; base ≠ 1".into()),
        _ => Err(type_err("log", &args)),
    }
}

fn math_pow(args: Vec<Value>) -> Result<Value, String> {
    match (args.first().and_then(as_f64), args.get(1).and_then(as_f64)) {
        (Some(b), Some(e)) => Ok(Value::Float(b.powf(e))),
        _ => Err(type_err("pow", &args)),
    }
}

fn math_sin(args: Vec<Value>) -> Result<Value, String> {
    match args.first().and_then(as_f64) {
        Some(x) => Ok(Value::Float(x.sin())),
        None    => Err(type_err("sin", &args)),
    }
}

fn math_cos(args: Vec<Value>) -> Result<Value, String> {
    match args.first().and_then(as_f64) {
        Some(x) => Ok(Value::Float(x.cos())),
        None    => Err(type_err("cos", &args)),
    }
}

fn math_tan(args: Vec<Value>) -> Result<Value, String> {
    match args.first().and_then(as_f64) {
        Some(x) => Ok(Value::Float(x.tan())),
        None    => Err(type_err("tan", &args)),
    }
}

fn math_asin(args: Vec<Value>) -> Result<Value, String> {
    match args.first().and_then(as_f64) {
        Some(x) if (-1.0..=1.0).contains(&x) => Ok(Value::Float(x.asin())),
        Some(_) => Err("mat::asin: argument must be in [-1, 1]".into()),
        None    => Err(type_err("asin", &args)),
    }
}

fn math_acos(args: Vec<Value>) -> Result<Value, String> {
    match args.first().and_then(as_f64) {
        Some(x) if (-1.0..=1.0).contains(&x) => Ok(Value::Float(x.acos())),
        Some(_) => Err("mat::acos: argument must be in [-1, 1]".into()),
        None    => Err(type_err("acos", &args)),
    }
}

fn math_atan(args: Vec<Value>) -> Result<Value, String> {
    match args.first().and_then(as_f64) {
        Some(x) => Ok(Value::Float(x.atan())),
        None    => Err(type_err("atan", &args)),
    }
}

fn math_atan2(args: Vec<Value>) -> Result<Value, String> {
    match (args.first().and_then(as_f64), args.get(1).and_then(as_f64)) {
        (Some(y), Some(x)) => Ok(Value::Float(y.atan2(x))),
        _ => Err(type_err("atan2", &args)),
    }
}

fn math_tanh(args: Vec<Value>) -> Result<Value, String> {
    match args.first().and_then(as_f64) {
        Some(x) => Ok(Value::Float(x.tanh())),
        None    => Err(type_err("tanh", &args)),
    }
}

fn math_sinh(args: Vec<Value>) -> Result<Value, String> {
    match args.first().and_then(as_f64) {
        Some(x) => Ok(Value::Float(x.sinh())),
        None    => Err(type_err("sinh", &args)),
    }
}

fn math_cosh(args: Vec<Value>) -> Result<Value, String> {
    match args.first().and_then(as_f64) {
        Some(x) => Ok(Value::Float(x.cosh())),
        None    => Err(type_err("cosh", &args)),
    }
}

fn math_sigmoid(args: Vec<Value>) -> Result<Value, String> {
    match args.first().and_then(as_f64) {
        Some(x) => Ok(Value::Float(1.0 / (1.0 + (-x).exp()))),
        None    => Err(type_err("sigmoid", &args)),
    }
}

fn math_abs(args: Vec<Value>) -> Result<Value, String> {
    match args.first() {
        Some(Value::Int(x))   => Ok(Value::Int(x.abs())),
        Some(Value::Float(x)) => Ok(Value::Float(x.abs())),
        _ => Err(type_err("abs", &args)),
    }
}

fn math_max(args: Vec<Value>) -> Result<Value, String> {
    match (args.first(), args.get(1)) {
        (Some(Value::Int(a)), Some(Value::Int(b))) => Ok(Value::Int(*a.max(b))),
        (Some(a), Some(b)) => match (as_f64(a), as_f64(b)) {
            (Some(fa), Some(fb)) => Ok(Value::Float(fa.max(fb))),
            _ => Err(type_err("max", &args)),
        },
        _ => Err(type_err("max", &args)),
    }
}

fn math_min(args: Vec<Value>) -> Result<Value, String> {
    match (args.first(), args.get(1)) {
        (Some(Value::Int(a)), Some(Value::Int(b))) => Ok(Value::Int(*a.min(b))),
        (Some(a), Some(b)) => match (as_f64(a), as_f64(b)) {
            (Some(fa), Some(fb)) => Ok(Value::Float(fa.min(fb))),
            _ => Err(type_err("min", &args)),
        },
        _ => Err(type_err("min", &args)),
    }
}

fn math_floor(args: Vec<Value>) -> Result<Value, String> {
    match args.first().and_then(as_f64) {
        Some(x) => Ok(Value::Float(x.floor())),
        None    => Err(type_err("floor", &args)),
    }
}

fn math_ceil(args: Vec<Value>) -> Result<Value, String> {
    match args.first().and_then(as_f64) {
        Some(x) => Ok(Value::Float(x.ceil())),
        None    => Err(type_err("ceil", &args)),
    }
}

fn math_round(args: Vec<Value>) -> Result<Value, String> {
    match args.first().and_then(as_f64) {
        Some(x) => Ok(Value::Float(x.round())),
        None    => Err(type_err("round", &args)),
    }
}

// ── std/random ────────────────────────────────────────────────────────────────

// The generator is `zymbol_intrinsics::random`, shared with the tree-walker so
// that one seed gives one sequence (G8); the host only supplies the first seed
// of a process that never called `semilla`.

fn rand_entero(args: Vec<Value>, host: &mut dyn Host) -> Result<Value, String> {
    match (args.first(), args.get(1)) {
        (Some(Value::Int(lo)), Some(Value::Int(hi))) if hi >= lo => {
            Ok(Value::Int(zymbol_intrinsics::random::entero(*lo, *hi, || host.entropy())))
        }
        (Some(Value::Int(lo)), Some(Value::Int(hi))) => {
            Err(format!("random::entero: {lo} to {hi} is out of range: the first is the lower one"))
        }
        _ => Err("random::entero: expected (###, ###)".into()),
    }
}

fn rand_rango(args: Vec<Value>, host: &mut dyn Host) -> Result<Value, String> {
    match args.first() {
        Some(Value::Int(n)) if *n > 0 => {
            Ok(Value::Int(zymbol_intrinsics::random::rango(*n, || host.entropy())))
        }
        Some(Value::Int(n)) => Err(format!("random::rango: {n} is out of range: it goes from 1")),
        _ => Err("random::rango: expected ###".into()),
    }
}

fn rand_peso_f64(_args: Vec<Value>, host: &mut dyn Host) -> Result<Value, String> {
    Ok(Value::Float(zymbol_intrinsics::random::peso_f64(|| host.entropy())))
}

fn rand_semilla(args: Vec<Value>) -> Result<Value, String> {
    match args.first() {
        Some(Value::Int(n)) => {
            zymbol_intrinsics::random::seed(*n);
            Ok(Value::Unit)
        }
        _ => Err("random::semilla: expected ###".into()),
    }
}

// ── std/json ───────────────────────────────────────────────────────────────────
//
// Mirrors zymbol-interpreter/src/stdlib/json.rs. Malformed JSON and encode
// failures are returned as soft `Value::Error` (catchable), not as `Err`.

/// Convert a serde_json value into a VM value.
fn json_to_value(v: serde_json::Value) -> Value {
    match v {
        serde_json::Value::Null => Value::Unit,
        serde_json::Value::Bool(b) => Value::Bool(b),
        serde_json::Value::Number(n) => {
            // Past the Zymbol range a JSON integer becomes a Float, as it does
            // in the tree-walker and as the browser's own parser would have it.
            match n.as_i64().filter(|i| num::in_int_range(*i)) {
                Some(i) => Value::Int(i),
                None => Value::Float(n.as_f64().unwrap_or(f64::NAN)),
            }
        }
        serde_json::Value::String(s) => Value::String(ZyStr::new(s)),
        serde_json::Value::Array(arr) => {
            Value::Array(Rc::new(arr.into_iter().map(json_to_value).collect()))
        }
        serde_json::Value::Object(map) => Value::NamedTuple(Rc::new(
            map.into_iter().map(|(k, v)| (k, json_to_value(v))).collect(),
        )),
    }
}

/// Convert a VM value into a serde_json value.
/// Tuples encode as arrays; named tuples as objects. Functions/errors become null.
fn value_to_json(v: &Value) -> serde_json::Value {
    match v {
        Value::Unit => serde_json::Value::Null,
        Value::Bool(b) => serde_json::Value::Bool(*b),
        Value::Int(i) => serde_json::json!(i),
        Value::Float(f) => serde_json::json!(f),
        Value::String(s) => serde_json::Value::String(s.as_str().to_string()),
        Value::Char(c) => serde_json::Value::String(c.to_string()),
        Value::Array(arr) | Value::Tuple(arr) => {
            serde_json::Value::Array(arr.iter().map(value_to_json).collect())
        }
        Value::NamedTuple(pairs) => serde_json::Value::Object(
            pairs.iter().map(|(k, v)| (k.clone(), value_to_json(v))).collect(),
        ),
        Value::Function(..) | Value::Closure(..) | Value::Error(_) => serde_json::Value::Null,
    }
}

fn json_decode(args: Vec<Value>) -> Result<Value, String> {
    match args.into_iter().next() {
        Some(Value::String(text)) => match serde_json::from_str::<serde_json::Value>(text.as_str()) {
            Ok(v) => Ok(json_to_value(v)),
            Err(e) => Ok(Value::Error(ZyStr::new(format!("##Parse({})", e)))),
        },
        _ => Err("json::decode: expected String".into()),
    }
}

/// Build a source→target key-rename table from a NamedTuple map argument.
fn build_rename_map(map: Value) -> Result<HashMap<String, String>, String> {
    match map {
        // An empty `()` (Unit) means "no renames" — decode_map behaves like decode.
        Value::Unit => Ok(HashMap::new()),
        Value::NamedTuple(pairs) => {
            let mut table = HashMap::with_capacity(pairs.len());
            for (src, dst) in pairs.iter() {
                match dst {
                    Value::String(name) => {
                        table.insert(src.clone(), name.as_str().to_string());
                    }
                    _ => {
                        return Err(format!(
                            "json::decode_map: map value for '{}' must be a String (the new name)",
                            src
                        ))
                    }
                }
            }
            Ok(table)
        }
        _ => Err("json::decode_map: expected a NamedTuple map as the second argument".into()),
    }
}

/// Recursively rename NamedTuple field names according to `table`, at any depth.
fn rekey(value: Value, table: &HashMap<String, String>) -> Value {
    match value {
        Value::NamedTuple(pairs) => Value::NamedTuple(Rc::new(
            pairs
                .iter()
                .map(|(k, v)| {
                    let new_key = table.get(k).cloned().unwrap_or_else(|| k.clone());
                    (new_key, rekey(v.clone(), table))
                })
                .collect(),
        )),
        Value::Array(items) => {
            Value::Array(Rc::new(items.iter().map(|v| rekey(v.clone(), table)).collect()))
        }
        Value::Tuple(items) => {
            Value::Tuple(Rc::new(items.iter().map(|v| rekey(v.clone(), table)).collect()))
        }
        other => other,
    }
}

fn json_decode_map(args: Vec<Value>) -> Result<Value, String> {
    let mut it = args.into_iter();
    let text = match it.next() {
        Some(Value::String(text)) => text,
        _ => return Err("json::decode_map: expected String as the first argument".into()),
    };
    let table = build_rename_map(it.next().unwrap_or(Value::Unit))?;
    match serde_json::from_str::<serde_json::Value>(text.as_str()) {
        Ok(v) => Ok(rekey(json_to_value(v), &table)),
        Err(e) => Ok(Value::Error(ZyStr::new(format!("##Parse({})", e)))),
    }
}

fn json_encode(args: Vec<Value>) -> Result<Value, String> {
    // Arity is validated by the compiler/dispatcher; one argument is guaranteed.
    let value = args.first().cloned().unwrap_or(Value::Unit);
    match serde_json::to_string(&value_to_json(&value)) {
        Ok(s) => Ok(Value::String(ZyStr::new(s))),
        Err(e) => Ok(Value::Error(ZyStr::new(format!("##Parse({})", e)))),
    }
}

// ── std/io ───────────────────────────────────────────────────────────────────
//
// Mirrors zymbol-interpreter/src/stdlib/io.rs. Filesystem failures are returned as
// soft `Value::Error("##IO(...)")` (catchable); a wrong argument type is a hard `Err`.

fn io_err(e: std::io::Error) -> Value {
    Value::Error(ZyStr::new(format!("##IO({})", e)))
}

/// A whole read is sized before it starts: a file larger than the program may
/// have is a `##Memory` that `!?` catches, not the end of the process (D-35).
fn io_read(args: Vec<Value>) -> Result<Value, String> {
    match args.into_iter().next() {
        Some(Value::String(path)) => {
            filepart::admit_whole(path.as_str())?;
            match std::fs::read_to_string(path.as_str()) {
                Ok(content) => Ok(Value::String(ZyStr::new(content))),
                Err(e) => Ok(io_err(e)),
            }
        }
        _ => Err("io::read: expected String path".into()),
    }
}

fn io_write(args: Vec<Value>) -> Result<Value, String> {
    let mut it = args.into_iter();
    match (it.next(), it.next()) {
        (Some(Value::String(path)), Some(Value::String(content))) => {
            match std::fs::write(path.as_str(), content.as_str().as_bytes()) {
                Ok(_) => Ok(Value::Unit),
                Err(e) => Ok(io_err(e)),
            }
        }
        _ => Err("io::write: expected (String, String)".into()),
    }
}

fn io_append(args: Vec<Value>) -> Result<Value, String> {
    use std::io::Write;
    let mut it = args.into_iter();
    match (it.next(), it.next()) {
        (Some(Value::String(path)), Some(Value::String(content))) => {
            match std::fs::OpenOptions::new().append(true).create(true).open(path.as_str()) {
                Ok(mut f) => match f.write_all(content.as_str().as_bytes()) {
                    Ok(_) => Ok(Value::Unit),
                    Err(e) => Ok(io_err(e)),
                },
                Err(e) => Ok(io_err(e)),
            }
        }
        _ => Err("io::append: expected (String, String)".into()),
    }
}

/// `read_bytes(path)`: one Char 0x00–0xFF per byte (D-22).
fn io_read_bytes(args: Vec<Value>) -> Result<Value, String> {
    match args.into_iter().next() {
        Some(Value::String(path)) => {
            filepart::admit_whole(path.as_str())?;
            match std::fs::read(path.as_str()) {
                Ok(bytes) => Ok(Value::String(ZyStr::new(filepart::text_of_bytes(bytes)?))),
                Err(e) => Ok(io_err(e)),
            }
        }
        _ => Err("io::read_bytes: expected String path".into()),
    }
}

/// The three arguments of a reader by parts: a path, a position, a count.
fn part_arguments(args: Vec<Value>, function: &str) -> Result<(ZyStr, i64, i64), String> {
    let mut it = args.into_iter();
    match (it.next(), it.next(), it.next()) {
        (Some(Value::String(path)), Some(Value::Int(from)), Some(Value::Int(count))) => Ok((path, from, count)),
        _ => Err(format!("io::{function}: expected (String, Int, Int)")),
    }
}

/// A part read, or why not: the file system's soft `##IO`, or a thrown error.
fn part(result: Result<Value, Failure>) -> Result<Value, String> {
    match result {
        Ok(v) => Ok(v),
        Err(Failure::Io(m)) => Ok(Value::Error(ZyStr::new(format!("##IO({})", m)))),
        Err(Failure::Error(m)) => Err(m),
    }
}

/// `read_lines(path, from, count)`: up to `count` lines from the byte `from`,
/// and where the next line starts, -1 at the end of the file (D-36).
fn io_read_lines(args: Vec<Value>) -> Result<Value, String> {
    let (path, from, count) = part_arguments(args, "read_lines")?;
    part(filepart::read_lines(path.as_str(), from, count).map(|(lines, next)| {
        let lines: Vec<Value> = lines.into_iter().map(|l| Value::String(ZyStr::new(l))).collect();
        Value::Tuple(Rc::new(Items::from(vec![Value::Array(Rc::new(Items::from(lines))), Value::Int(next)])))
    }))
}

/// `read_bytes_at(path, from, count)`: up to `count` bytes from the byte
/// `from`, one Char each as `read_bytes` (D-36).
fn io_read_bytes_at(args: Vec<Value>) -> Result<Value, String> {
    let (path, from, count) = part_arguments(args, "read_bytes_at")?;
    part(filepart::read_bytes_at(path.as_str(), from, count).and_then(|(bytes, next)| {
        let text = filepart::text_of_bytes(bytes).map_err(Failure::Error)?;
        Ok(Value::Tuple(Rc::new(Items::from(vec![Value::String(ZyStr::new(text)), Value::Int(next)]))))
    }))
}

/// `write_bytes(path, bytes)`: each Char as one byte; one past 0xFF is a
/// `##Range` and the file is not touched (D-22).
fn io_write_bytes(args: Vec<Value>) -> Result<Value, String> {
    let mut it = args.into_iter();
    match (it.next(), it.next()) {
        (Some(Value::String(path)), Some(Value::String(text))) => {
            let bytes = zymbol_intrinsics::bytes::bytes_of(text.as_str())
                .map_err(zymbol_intrinsics::bytes::not_a_byte)?;
            match std::fs::write(path.as_str(), bytes) {
                Ok(_) => Ok(Value::Unit),
                Err(e) => Ok(io_err(e)),
            }
        }
        _ => Err("io::write_bytes: expected (String, String)".into()),
    }
}

fn io_exists(args: Vec<Value>) -> Result<Value, String> {
    match args.into_iter().next() {
        Some(Value::String(path)) => Ok(Value::Bool(std::path::Path::new(path.as_str()).exists())),
        _ => Err("io::exists: expected String path".into()),
    }
}

fn io_delete(args: Vec<Value>) -> Result<Value, String> {
    match args.into_iter().next() {
        Some(Value::String(path)) => {
            let p = std::path::Path::new(path.as_str());
            let result = if p.is_dir() {
                std::fs::remove_dir_all(p)
            } else {
                std::fs::remove_file(p)
            };
            match result {
                Ok(_) => Ok(Value::Unit),
                Err(e) => Ok(io_err(e)),
            }
        }
        _ => Err("io::delete: expected String path".into()),
    }
}

fn io_list(args: Vec<Value>) -> Result<Value, String> {
    match args.into_iter().next() {
        Some(Value::String(path)) => match std::fs::read_dir(path.as_str()) {
            Ok(entries) => {
                let mut names = Vec::new();
                for entry in entries.flatten() {
                    names.push(Value::String(ZyStr::new(
                        entry.file_name().to_string_lossy().into_owned(),
                    )));
                }
                Ok(Value::Array(Rc::new(Items::from(names))))
            }
            Err(e) => Ok(io_err(e)),
        },
        _ => Err("io::list: expected String path".into()),
    }
}

fn io_mkdir(args: Vec<Value>) -> Result<Value, String> {
    match args.into_iter().next() {
        Some(Value::String(path)) => match std::fs::create_dir_all(path.as_str()) {
            Ok(_) => Ok(Value::Unit),
            Err(e) => Ok(io_err(e)),
        },
        _ => Err("io::mkdir: expected String path".into()),
    }
}

// ── std/net ──────────────────────────────────────────────────────────────────
//
// Mirrors zymbol-interpreter/src/stdlib/net.rs. Network failures are returned as
// soft `Value::Error("##Network(...)")` (catchable); a wrong argument type is a hard `Err`.
// The request itself is the host's (`Host::http`); a host without a network
// answers with a hard error, which a compiler without `http` never lets a
// program reach, since it refuses `<# std/net`.

fn net_err(msg: impl Into<String>) -> Value {
    Value::Error(ZyStr::new(format!("##Network({})", msg.into())))
}

/// Parse the optional headers arg: Array of 2-element (String, String) tuples.
fn parse_headers(arg: Option<Value>, fname: &str) -> Result<Vec<(String, String)>, String> {
    let value = match arg {
        None => return Ok(Vec::new()),
        Some(v) => v,
    };
    let bad = || format!("{}: headers must be an Array of (String, String) tuples", fname);
    match value {
        Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items.iter() {
                match item {
                    Value::Tuple(pair) if pair.len() == 2 => match (&pair[0], &pair[1]) {
                        (Value::String(k), Value::String(v)) => {
                            out.push((k.as_str().to_string(), v.as_str().to_string()))
                        }
                        _ => return Err(bad()),
                    },
                    _ => return Err(bad()),
                }
            }
            Ok(out)
        }
        _ => Err(bad()),
    }
}

/// The body as a String, a network failure as a soft error, no network at all
/// as a hard one.
fn response_to_value(resp: Result<String, HttpError>) -> Result<Value, String> {
    match resp {
        Ok(body) => Ok(Value::String(ZyStr::new(body))),
        Err(HttpError::Network(e)) => Ok(net_err(e)),
        Err(HttpError::Unavailable(e)) => Err(e),
    }
}

use zymbol_common::net::Limit;

/// A time limit as the program wrote it: seconds, an Int or a Float, `0` or
/// more (ZethyCLI G1).
fn limit_of(arg: Value, fname: &str) -> Result<Limit, String> {
    match arg {
        Value::Int(n) if n >= 0 => Ok(Limit::Int(n)),
        Value::Float(f) if f >= 0.0 && f.is_finite() => Ok(Limit::Float(f)),
        _ => Err(zymbol_common::net::bad_limit_message(fname)),
    }
}

/// The seconds this request waits: the limit after its headers when it gave
/// one (`0` is none), the process's otherwise (`net::timeout`), `None` for none.
fn parse_limit(arg: Option<Value>, fname: &str) -> Result<Option<f64>, String> {
    let own = arg.map(|v| limit_of(v, fname)).transpose()?;
    Ok(zymbol_common::net::effective(own))
}

/// `net::timeout(s)`: the process's limit from now on, and the one it replaces.
fn net_timeout(args: Vec<Value>) -> Result<Value, String> {
    let limit = match args.into_iter().next() {
        Some(v) => limit_of(v, "net::timeout")?,
        None => return Err(zymbol_common::net::bad_limit_message("net::timeout")),
    };
    Ok(match zymbol_common::net::set_default(limit) {
        Limit::Int(n) => Value::Int(n),
        Limit::Float(f) => Value::Float(f),
    })
}

fn net_get(args: Vec<Value>, host: &mut dyn Host) -> Result<Value, String> {
    let mut it = args.into_iter();
    let url = match it.next() {
        Some(Value::String(u)) => u,
        _ => return Err("net::get: expected String url".into()),
    };
    let headers = parse_headers(it.next(), "net::get")?;
    let timeout = parse_limit(it.next(), "net::get")?;
    response_to_value(host.http(HttpRequest {
        method: HttpMethod::Get, url: url.as_str(), headers: &headers, body: None, timeout,
    }))
}

fn net_post_as(args: Vec<Value>, host: &mut dyn Host, fname: &str, content_type: &str) -> Result<Value, String> {
    let mut it = args.into_iter();
    match (it.next(), it.next()) {
        (Some(Value::String(url)), Some(Value::String(body))) => {
            let headers = parse_headers(it.next(), fname)?;
            let timeout = parse_limit(it.next(), fname)?;
            response_to_value(host.http(HttpRequest {
                method: HttpMethod::Post, url: url.as_str(), headers: &headers,
                body: Some((content_type, body.as_str())), timeout,
            }))
        }
        _ => Err(format!("{}: expected (String, String)", fname)),
    }
}

fn net_head(args: Vec<Value>, host: &mut dyn Host) -> Result<Value, String> {
    let mut it = args.into_iter();
    match it.next() {
        Some(Value::String(url)) => match host.http_head(url.as_str(), parse_limit(it.next(), "net::head")?) {
            Ok(b) => Ok(Value::Bool(b)),
            Err(HttpError::Network(_)) => Ok(Value::Bool(false)),
            Err(HttpError::Unavailable(e)) => Err(e),
        },
        _ => Err("net::head: expected String url".into()),
    }
}

fn net_dispatch(builtin_id: u16, args: Vec<Value>, host: &mut dyn Host) -> Result<Value, String> {
    match builtin_id {
        B::NET_GET       => net_get(args, host),
        B::NET_POST      => net_post_as(args, host, "net::post", "text/plain"),
        B::NET_POST_JSON => net_post_as(args, host, "net::post_json", "application/json"),
        B::NET_HEAD      => net_head(args, host),
        B::NET_TIMEOUT   => net_timeout(args),
        other => Err(format!("unknown net builtin id {}", other)),
    }
}

// ── std/time ──────────────────────────────────────────────────────────────────
//
// Adapter only. The clock, the civil calendar and every rule about what a month
// is live in `zymbol_intrinsics::time`, shared with the tree-walker: a table of
// names can be kept in step between two engines by reading them side by side,
// and a leap year cannot. What differs here is unboxing, and nothing else.
//
// A soft error is `##Time(...)`, catchable like `##IO`; a wrong argument type
// is `Err`, which stops the program, because it is the caller's bug.

use zymbol_intrinsics::time as zt;

fn time_soft(message: String) -> Value {
    Value::Error(ZyStr::new(format!("##Time({})", message)))
}

fn time_int(v: Option<&Value>) -> Option<i64> {
    match v {
        Some(Value::Int(i)) => Some(*i),
        _ => None,
    }
}

fn time_text(v: Option<&Value>) -> Option<&str> {
    match v {
        Some(Value::String(s)) => Some(s.as_str()),
        _ => None,
    }
}

/// The optional trailing zone: absent, or present and text. `Err(())` is a
/// zone argument that is not a String, which is a call the caller got wrong.
fn time_zone(args: &[Value], from: usize) -> Result<Option<&str>, ()> {
    match args.get(from) {
        None => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        Some(_) => Err(()),
    }
}

fn time_now(_args: Vec<Value>, host: &mut dyn Host) -> Result<Value, String> {
    Ok(Value::Int(host.clock().now_ms()))
}

fn time_today(args: Vec<Value>, host: &mut dyn Host) -> Result<Value, String> {
    let zone = time_zone(&args, 0).map_err(|_| "time::today: expected an optional zone String".to_string())?;
    Ok(match zt::call_today_with(host.clock(), zone) {
        Ok(s) => Value::String(ZyStr::new(s)),
        Err(e) => time_soft(e),
    })
}

fn time_parts(args: Vec<Value>, host: &mut dyn Host) -> Result<Value, String> {
    let expected = "time::parts: expected (### epoch [, zone])";
    let epoch = time_int(args.first()).ok_or_else(|| expected.to_string())?;
    let zone = time_zone(&args, 1).map_err(|_| expected.to_string())?;
    Ok(match zt::call_parts_with(host.clock(), epoch, zone) {
        Ok(p) => Value::NamedTuple(Rc::new(
            zt::parts_fields(&p)
                .into_iter()
                .map(|(k, v)| (k.to_string(), Value::Int(v)))
                .collect(),
        )),
        Err(e) => time_soft(e),
    })
}

fn time_of(args: Vec<Value>, host: &mut dyn Host) -> Result<Value, String> {
    let expected = "time::of: expected (year, month, day) or (year, month, day, hour, minute, second), each ###, plus an optional zone";
    // The zone is text and every field is a number, so a trailing String is the
    // zone and nothing else can be — no counting of arguments decides it.
    let cut = args.len().saturating_sub(1);
    let (fields, zone) = match args.last() {
        Some(Value::String(s)) => (&args[..cut], Some(s.as_str())),
        _ => (&args[..], None),
    };
    let mut numbers = Vec::with_capacity(fields.len());
    for v in fields {
        match v {
            Value::Int(i) => numbers.push(*i),
            _ => return Err(expected.to_string()),
        }
    }
    Ok(match zt::call_of_with(host.clock(), &numbers, zone) {
        Ok(ms) => Value::Int(ms),
        Err(e) => time_soft(e),
    })
}

fn time_format(args: Vec<Value>, host: &mut dyn Host) -> Result<Value, String> {
    let expected = "time::format: expected (### epoch, \"pattern\" [, zone])";
    let epoch = time_int(args.first()).ok_or_else(|| expected.to_string())?;
    let pattern = time_text(args.get(1)).ok_or_else(|| expected.to_string())?;
    let zone = time_zone(&args, 2).map_err(|_| expected.to_string())?;
    Ok(match zt::call_format_with(host.clock(), epoch, pattern, zone) {
        Ok(s) => Value::String(ZyStr::new(s)),
        Err(e) => time_soft(e),
    })
}

fn time_add(args: Vec<Value>, host: &mut dyn Host) -> Result<Value, String> {
    let expected = "time::add: expected (### epoch, ### count, \"unit\" [, zone])";
    let epoch = time_int(args.first()).ok_or_else(|| expected.to_string())?;
    let count = time_int(args.get(1)).ok_or_else(|| expected.to_string())?;
    let unit = time_text(args.get(2)).ok_or_else(|| expected.to_string())?;
    let zone = time_zone(&args, 3).map_err(|_| expected.to_string())?;
    Ok(match zt::call_add_with(host.clock(), epoch, count, unit, zone) {
        Ok(ms) => Value::Int(ms),
        Err(e) => time_soft(e),
    })
}

fn time_diff(args: Vec<Value>, host: &mut dyn Host) -> Result<Value, String> {
    let expected = "time::diff: expected (### a, ### b, \"unit\" [, zone])";
    let a = time_int(args.first()).ok_or_else(|| expected.to_string())?;
    let b = time_int(args.get(1)).ok_or_else(|| expected.to_string())?;
    let unit = time_text(args.get(2)).ok_or_else(|| expected.to_string())?;
    let zone = time_zone(&args, 3).map_err(|_| expected.to_string())?;
    Ok(match zt::call_diff_with(host.clock(), a, b, unit, zone) {
        Ok(n) => Value::Int(n),
        Err(e) => time_soft(e),
    })
}

// ── std/text ───────────────────────────────────────────────────────────────────
//
// Case (D-18). The rules are `zymbol_intrinsics::text`, shared with the
// tree-walker's `stdlib/text.rs`, whose words the error repeats.

fn text_case(args: Vec<Value>, fname: &str) -> Result<Value, String> {
    use zymbol_intrinsics::text;
    let s = |x: String| Value::String(ZyStr::new(x));
    match (args.first(), fname) {
        (Some(Value::String(v)), "upper") => Ok(s(text::upper(v.as_str()))),
        (Some(Value::String(v)), "lower") => Ok(s(text::lower(v.as_str()))),
        (Some(Value::String(v)), _) => Ok(s(text::fold(v.as_str()))),
        (Some(Value::Char(c)), "upper") => Ok(s(text::upper_char(*c))),
        (Some(Value::Char(c)), "lower") => Ok(s(text::lower_char(*c))),
        (Some(Value::Char(c)), _) => Ok(Value::Char(text::fold_char(*c))),
        (other, _) => Err(text_wrong_type(fname, other)),
    }
}

/// The words of every std/text refusal: the tree-walker's `stdlib/text.rs`
/// `wrong_type`, a `##Type` named by the type.
fn text_wrong_type(fname: &str, got: Option<&Value>) -> String {
    format!(
        "text::{fname}: argument type must be String or Char, got {}",
        got.map(|v| v.type_label()).unwrap_or_else(|| "nothing".to_string())
    )
}

/// `graphemes(s)`: an Array of Strings, one extended grapheme cluster each (D-19).
fn text_graphemes(args: Vec<Value>) -> Result<Value, String> {
    let parts: Vec<Value> = match args.first() {
        Some(Value::String(v)) => zymbol_intrinsics::text::graphemes(v.as_str())
            .into_iter().map(|g| Value::String(ZyStr::from_str_ref(g))).collect(),
        Some(Value::Char(c)) => vec![Value::String(ZyStr::new(c.to_string()))],
        other => return Err(text_wrong_type("graphemes", other)),
    };
    Ok(Value::Array(Rc::new(Items::from(parts))))
}

/// `utf8(s)`: the bytes of `s` in UTF-8, as a text of bytes (C-2).
fn text_utf8(args: Vec<Value>) -> Result<Value, String> {
    use zymbol_intrinsics::bytes;
    match args.first() {
        Some(Value::String(v)) => Ok(Value::String(ZyStr::new(bytes::utf8_of(v.as_str())))),
        Some(Value::Char(c)) => Ok(Value::String(ZyStr::new(bytes::utf8_of(&c.to_string())))),
        other => Err(text_wrong_type("utf8", other)),
    }
}

/// `from_utf8(b)`: the text a text of bytes encodes in UTF-8 (C-2). Bytes that
/// are not UTF-8 are a soft `##IO`; a Char past 0xFF, a `##Range`.
fn text_from_utf8(args: Vec<Value>) -> Result<Value, String> {
    use zymbol_intrinsics::bytes;
    let read = match args.first() {
        Some(Value::String(v)) => bytes::from_utf8(v.as_str()),
        Some(Value::Char(c)) => bytes::from_utf8(&c.to_string()),
        other => return Err(text_wrong_type("from_utf8", other)),
    };
    match read {
        Ok(text) => Ok(Value::String(ZyStr::new(text))),
        Err(bytes::FromUtf8Error::Invalid { valid }) => {
            Ok(Value::Error(ZyStr::new(format!("##IO({})", bytes::not_utf8(valid)))))
        }
        Err(bytes::FromUtf8Error::NotAByte(c)) => Err(bytes::not_a_byte_from_utf8(c)),
    }
}

// ── std/bits ───────────────────────────────────────────────────────────────────
//
// The bits of an integer and words of several bytes (D-28). The rules and the
// messages are `zymbol_intrinsics::bits`, shared with the tree-walker's
// `stdlib/bits.rs`; a message's words choose its family (errkind).

fn bits_call(f: &str, args: Vec<Value>) -> Result<Value, String> {
    use zymbol_intrinsics::bits::{call, Arg, Out};
    let held: Vec<Arg> = args
        .iter()
        .map(|v| match v {
            Value::Int(n) => Arg::Int(*n),
            Value::Char(c) => Arg::Char(*c),
            Value::String(s) => Arg::Text(s.as_str()),
            other => Arg::Other(other.type_label()),
        })
        .collect();
    match call(f, &held)? {
        Out::Int(n) => Ok(Value::Int(n)),
        Out::Bytes(s) => Ok(Value::String(ZyStr::new(s))),
    }
}

// ── std/proc ───────────────────────────────────────────────────────────────────
//
// Another program, started and talked to while it runs (PROCESSES.md). What it
// does and every message are `zymbol_common::proc`'s, shared with the tree-walker.

fn proc_call(name: &str, args: Vec<Value>) -> Result<Value, String> {
    use zymbol_common::proc::{call, Answer, Arg, Failure};
    let args = args
        .iter()
        .map(|v| match v {
            Value::String(s) => Arg::Text(s.as_str().to_string()),
            Value::Int(n) => Arg::Int(*n),
            Value::Array(items) => items
                .iter()
                .map(|v| match v {
                    Value::String(s) => Some(s.as_str().to_string()),
                    Value::Char(c) => Some(c.to_string()),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()
                .map_or(Arg::Other, Arg::Texts),
            _ => Arg::Other,
        })
        .collect();
    match call(name, args) {
        Ok(Answer::Unit) => Ok(Value::Unit),
        Ok(Answer::Int(n)) => Ok(Value::Int(n)),
        Ok(Answer::Bytes(s)) => Ok(Value::String(ZyStr::new(s))),
        Err(Failure::Io(message)) => Ok(Value::Error(ZyStr::new(format!("##IO({})", message)))),
        Err(Failure::Hard(message)) => Err(message),
    }
}

// ── std/mem ────────────────────────────────────────────────────────────────────
//
// The memory a program has, read live (D-35). The numbers are
// `zymbol_common::memory`'s, shared with the tree-walker's `stdlib/mem.rs`.

fn mem_call(name: &str) -> Result<Value, String> {
    Ok(match zymbol_common::memory::std_call(name) {
        Some(Ok(n)) => Value::Int(n),
        Some(Err(message)) => Value::Error(ZyStr::new(format!("##IO({})", message))),
        None => unreachable!("std/mem has only its own ids"),
    })
}

// ── std/term ───────────────────────────────────────────────────────────────────
//
// Terminal display metrics. Mirrors zymbol-interpreter/src/stdlib/term.rs.
// Width is measured in terminal columns over grapheme clusters, which is not the
// same as grapheme count (`$#`): CJK and most emoji take two columns each.

use unicode_segmentation::UnicodeSegmentation as _;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

fn term_pad(s: &str, cols: i64, on_left: bool) -> String {
    let deficit = cols - UnicodeWidthStr::width(s) as i64;
    if deficit <= 0 {
        return s.to_string();
    }
    let spaces = " ".repeat(deficit as usize);
    if on_left { format!("{spaces}{s}") } else { format!("{s}{spaces}") }
}

fn term_center_str(s: &str, cols: i64) -> String {
    let deficit = cols - UnicodeWidthStr::width(s) as i64;
    if deficit <= 0 {
        return s.to_string();
    }
    let left = deficit / 2;
    let right = deficit - left;
    format!("{}{s}{}", " ".repeat(left as usize), " ".repeat(right as usize))
}

fn term_truncate_str(s: &str, cols: i64) -> String {
    if UnicodeWidthStr::width(s) as i64 <= cols {
        return s.to_string();
    }
    let mut used = 0i64;
    let mut out = String::new();
    for g in s.graphemes(true) {
        let w = UnicodeWidthStr::width(g) as i64;
        if used + w > cols {
            break;
        }
        out.push_str(g);
        used += w;
    }
    out
}

fn term_width(args: Vec<Value>) -> Result<Value, String> {
    match args.first() {
        Some(Value::String(s)) => Ok(Value::Int(UnicodeWidthStr::width(s.as_str()) as i64)),
        Some(Value::Char(c))   => Ok(Value::Int(UnicodeWidthChar::width(*c).unwrap_or(0) as i64)),
        other => Err(format!(
            "term::width: expected a String or Char, got {}",
            other.map(|v| v.type_label()).unwrap_or_else(|| "nothing".to_string())
        )),
    }
}

fn term_pad_left(args: Vec<Value>) -> Result<Value, String> {
    match (args.first(), args.get(1)) {
        (Some(Value::String(s)), Some(Value::Int(n))) => Ok(Value::String(ZyStr::new(term_pad(s.as_str(), *n, true)))),
        _ => Err("term::pad_left: expected (String, ###)".into()),
    }
}

fn term_pad_right(args: Vec<Value>) -> Result<Value, String> {
    match (args.first(), args.get(1)) {
        (Some(Value::String(s)), Some(Value::Int(n))) => Ok(Value::String(ZyStr::new(term_pad(s.as_str(), *n, false)))),
        _ => Err("term::pad_right: expected (String, ###)".into()),
    }
}

fn term_center(args: Vec<Value>) -> Result<Value, String> {
    match (args.first(), args.get(1)) {
        (Some(Value::String(s)), Some(Value::Int(n))) => Ok(Value::String(ZyStr::new(term_center_str(s.as_str(), *n)))),
        _ => Err("term::center: expected (String, ###)".into()),
    }
}

fn term_truncate(args: Vec<Value>) -> Result<Value, String> {
    match (args.first(), args.get(1)) {
        (Some(Value::String(s)), Some(Value::Int(n))) => Ok(Value::String(ZyStr::new(term_truncate_str(s.as_str(), *n)))),
        _ => Err("term::truncate: expected (String, ###)".into()),
    }
}

// ── Dispatch ──────────────────────────────────────────────────────────────────

pub fn call(builtin_id: u16, args: Vec<Value>, host: &mut dyn Host) -> Result<Value, String> {
    match builtin_id {
        B::SQRT    => math_sqrt(args),
        B::EXP     => math_exp(args),
        B::LN      => math_ln(args),
        B::LOG     => math_log(args),
        B::POW     => math_pow(args),
        B::SIN     => math_sin(args),
        B::COS     => math_cos(args),
        B::TAN     => math_tan(args),
        B::ASIN    => math_asin(args),
        B::ACOS    => math_acos(args),
        B::ATAN    => math_atan(args),
        B::ATAN2   => math_atan2(args),
        B::TANH    => math_tanh(args),
        B::SINH    => math_sinh(args),
        B::COSH    => math_cosh(args),
        B::SIGMOID => math_sigmoid(args),
        B::ABS     => math_abs(args),
        B::MAX     => math_max(args),
        B::MIN     => math_min(args),
        B::FLOOR   => math_floor(args),
        B::CEIL    => math_ceil(args),
        B::ROUND   => math_round(args),
        B::RAND_ENTERO   => rand_entero(args, host),
        B::RAND_RANGO    => rand_rango(args, host),
        B::RAND_PESO_F64 => rand_peso_f64(args, host),
        B::RAND_SEMILLA  => rand_semilla(args),
        B::JSON_DECODE   => json_decode(args),
        B::JSON_DECODE_MAP => json_decode_map(args),
        B::JSON_ENCODE   => json_encode(args),
        B::IO_READ       => io_read(args),
        B::IO_WRITE      => io_write(args),
        B::IO_APPEND     => io_append(args),
        B::IO_EXISTS     => io_exists(args),
        B::IO_DELETE     => io_delete(args),
        B::IO_LIST       => io_list(args),
        B::IO_MKDIR      => io_mkdir(args),
        B::IO_READ_BYTES  => io_read_bytes(args),
        B::IO_WRITE_BYTES => io_write_bytes(args),
        B::IO_READ_LINES    => io_read_lines(args),
        B::IO_READ_BYTES_AT => io_read_bytes_at(args),
        B::TEXT_UPPER     => text_case(args, "upper"),
        B::TEXT_LOWER     => text_case(args, "lower"),
        B::TEXT_FOLD      => text_case(args, "fold"),
        B::TEXT_GRAPHEMES => text_graphemes(args),
        B::TEXT_UTF8      => text_utf8(args),
        B::TEXT_FROM_UTF8 => text_from_utf8(args),
        B::BITS_AND       => bits_call("and", args),
        B::BITS_OR        => bits_call("or", args),
        B::BITS_XOR       => bits_call("xor", args),
        B::BITS_SHL       => bits_call("shl", args),
        B::BITS_SHR       => bits_call("shr", args),
        B::BITS_NOT       => bits_call("not", args),
        B::BITS_TO_LE     => bits_call("to_le", args),
        B::BITS_TO_BE     => bits_call("to_be", args),
        B::BITS_FROM_LE   => bits_call("from_le", args),
        B::BITS_FROM_BE   => bits_call("from_be", args),
        B::BITS_SIGNED    => bits_call("signed", args),
        B::MEM_AVAILABLE  => mem_call("available"),
        B::MEM_RESERVE    => mem_call("reserve"),
        B::MEM_USED       => mem_call("used"),
        B::MEM_TOTAL      => mem_call("total"),
        B::PROC_START       => proc_call("start", args),
        B::PROC_WRITE       => proc_call("write", args),
        B::PROC_READ        => proc_call("read", args),
        B::PROC_READ_ERR    => proc_call("read_err", args),
        B::PROC_CLOSE_INPUT => proc_call("close_input", args),
        B::PROC_WAIT        => proc_call("wait", args),
        B::PROC_STOP        => proc_call("stop", args),
        B::TERM_WIDTH     => term_width(args),
        B::TERM_PAD_LEFT  => term_pad_left(args),
        B::TERM_PAD_RIGHT => term_pad_right(args),
        B::TERM_CENTER    => term_center(args),
        B::TERM_TRUNCATE  => term_truncate(args),
        B::TIME_NOW       => time_now(args, host),
        B::TIME_TODAY     => time_today(args, host),
        B::TIME_PARTS     => time_parts(args, host),
        B::TIME_OF        => time_of(args, host),
        B::TIME_FORMAT    => time_format(args, host),
        B::TIME_ADD       => time_add(args, host),
        B::TIME_DIFF      => time_diff(args, host),
        id if (B::NET_GET..=B::NET_TIMEOUT).contains(&id) => net_dispatch(id, args, host),
        id if (B::DB_CONNECT..=B::DB_TABLE_EXISTS).contains(&id) => host.db(id, args),
        other => Err(format!("unknown builtin id {}", other)),
    }
}

