//! std/io — filesystem operations for Zymbol-Lang.
//!
//! Operations on a path. Failures (missing file, permissions, …) are returned as
//! a soft `Value::Error` of kind "IO" so they can be caught with try-catch.
//! A wrong argument type is a programmer error and aborts with a hard `RuntimeError`.
//!
//!   read(path)         -> String | Error
//!   write(path, text)  -> Unit | Error
//!   append(path, text) -> Unit | Error
//!   exists(path)       -> Bool            (never fails)
//!   delete(path)       -> Unit | Error    (file or directory)
//!   list(dir)          -> Array<String> | Error
//!   mkdir(path)        -> Unit | Error    (creates parent directories)
//!   read_bytes(path)   -> String | Error  (one Char 0x00–0xFF per byte, D-22)
//!   write_bytes(path, bytes) -> Unit | Error  (a Char past 0xFF is ##Range)
//!   read_lines(path, from, count)    -> (Array<String>, Int) | Error  (D-36)
//!   read_bytes_at(path, from, count) -> (String, Int) | Error        (D-36)
//!
//! A whole read is sized before it starts: a file larger than the program may
//! have is a `##Memory` that `!?` catches, not the end of the process (D-35).
//! The two readers by parts take one from the byte `from` and answer with
//! where the next part starts, `-1` at the end (`zymbol_common::filepart`).
//!
//! For localized names, use the i18n three-layer pattern to re-export under the
//! target language's names (e.g. Spanish: leer, escribir, agregar, existe, …).

use crate::{ErrorValue, FunctionDef, Result, RuntimeError, Value};
use std::collections::HashMap;
use std::rc::Rc;
use zymbol_common::filepart::{self, Failure};
use zymbol_span::Span;

/// A thrown error, its family read from its words (`##Memory`, `##Range`).
fn thrown(message: String, span: Span) -> RuntimeError {
    RuntimeError::Generic { message, span }
}

/// io::read("path") -> String | Error
fn io_read(args: Vec<Value>, span: Span) -> Result<Value> {
    match args.into_iter().next() {
        Some(Value::String(path)) => {
            filepart::admit_whole(&path).map_err(|m| thrown(m, span))?;
            match std::fs::read_to_string(&path) {
                Ok(content) => Ok(Value::String(content.into())),
                Err(e) => Ok(Value::error(ErrorValue::io(e.to_string()))),
            }
        }
        _ => Err(RuntimeError::Generic {
            message: "io::read: expected String path".into(),
            span,
        }),
    }
}

/// io::write("path", "content") -> Unit | Error
fn io_write(args: Vec<Value>, span: Span) -> Result<Value> {
    let mut it = args.into_iter();
    match (it.next(), it.next()) {
        (Some(Value::String(path)), Some(Value::String(content))) => {
            match std::fs::write(&path, content.as_bytes()) {
                Ok(_) => Ok(Value::Unit),
                Err(e) => Ok(Value::error(ErrorValue::io(e.to_string()))),
            }
        }
        _ => Err(RuntimeError::Generic {
            message: "io::write: expected (String, String)".into(),
            span,
        }),
    }
}

/// io::append("path", "content") -> Unit | Error
fn io_append(args: Vec<Value>, span: Span) -> Result<Value> {
    use std::io::Write;
    let mut it = args.into_iter();
    match (it.next(), it.next()) {
        (Some(Value::String(path)), Some(Value::String(content))) => {
            match std::fs::OpenOptions::new().append(true).create(true).open(&path) {
                Ok(mut f) => match f.write_all(content.as_bytes()) {
                    Ok(_) => Ok(Value::Unit),
                    Err(e) => Ok(Value::error(ErrorValue::io(e.to_string()))),
                },
                Err(e) => Ok(Value::error(ErrorValue::io(e.to_string()))),
            }
        }
        _ => Err(RuntimeError::Generic {
            message: "io::append: expected (String, String)".into(),
            span,
        }),
    }
}

/// io::exists("path") -> Bool
fn io_exists(args: Vec<Value>, span: Span) -> Result<Value> {
    match args.into_iter().next() {
        Some(Value::String(path)) => Ok(Value::Bool(std::path::Path::new(&path).exists())),
        _ => Err(RuntimeError::Generic {
            message: "io::exists: expected String path".into(),
            span,
        }),
    }
}

/// io::delete("path") -> Unit | Error  (file or directory)
fn io_delete(args: Vec<Value>, span: Span) -> Result<Value> {
    match args.into_iter().next() {
        Some(Value::String(path)) => {
            let p = std::path::Path::new(&path);
            let result = if p.is_dir() {
                std::fs::remove_dir_all(p)
            } else {
                std::fs::remove_file(p)
            };
            match result {
                Ok(_) => Ok(Value::Unit),
                Err(e) => Ok(Value::error(ErrorValue::io(e.to_string()))),
            }
        }
        _ => Err(RuntimeError::Generic {
            message: "io::delete: expected String path".into(),
            span,
        }),
    }
}

/// io::list("dir") -> Array<String> | Error
fn io_list(args: Vec<Value>, span: Span) -> Result<Value> {
    match args.into_iter().next() {
        Some(Value::String(path)) => match std::fs::read_dir(&path) {
            Ok(entries) => {
                let mut names = Vec::new();
                for entry in entries.flatten() {
                    names.push(Value::String(entry.file_name().to_string_lossy().into_owned().into()));
                }
                Ok(Value::array(names))
            }
            Err(e) => Ok(Value::error(ErrorValue::io(e.to_string()))),
        },
        _ => Err(RuntimeError::Generic {
            message: "io::list: expected String path".into(),
            span,
        }),
    }
}

/// io::mkdir("path") -> Unit | Error  (creates parent directories)
fn io_mkdir(args: Vec<Value>, span: Span) -> Result<Value> {
    match args.into_iter().next() {
        Some(Value::String(path)) => match std::fs::create_dir_all(&path) {
            Ok(_) => Ok(Value::Unit),
            Err(e) => Ok(Value::error(ErrorValue::io(e.to_string()))),
        },
        _ => Err(RuntimeError::Generic {
            message: "io::mkdir: expected String path".into(),
            span,
        }),
    }
}

/// io::read_bytes("path") -> String | Error — one Char 0x00–0xFF per byte, so
/// a file that is not UTF-8 can be read and written back as it was (D-22).
fn io_read_bytes(args: Vec<Value>, span: Span) -> Result<Value> {
    match args.into_iter().next() {
        Some(Value::String(path)) => {
            filepart::admit_whole(&path).map_err(|m| thrown(m, span))?;
            match std::fs::read(&path) {
                Ok(bytes) => Ok(Value::String(filepart::text_of_bytes(bytes).map_err(|m| thrown(m, span))?.into())),
                Err(e) => Ok(Value::error(ErrorValue::io(e.to_string()))),
            }
        }
        _ => Err(RuntimeError::Generic {
            message: "io::read_bytes: expected String path".into(),
            span,
        }),
    }
}

/// io::write_bytes("path", bytes) -> Unit | Error — each Char as one byte; a
/// Char past 0xFF is no byte, a `##Range`, and the file is not touched.
fn io_write_bytes(args: Vec<Value>, span: Span) -> Result<Value> {
    let mut it = args.into_iter();
    match (it.next(), it.next()) {
        (Some(Value::String(path)), Some(Value::String(text))) => {
            let bytes = zymbol_intrinsics::bytes::bytes_of(&text).map_err(|c| RuntimeError::Generic {
                message: zymbol_intrinsics::bytes::not_a_byte(c),
                span,
            })?;
            match std::fs::write(&path, bytes) {
                Ok(_) => Ok(Value::Unit),
                Err(e) => Ok(Value::error(ErrorValue::io(e.to_string()))),
            }
        }
        _ => Err(RuntimeError::Generic {
            message: "io::write_bytes: expected (String, String)".into(),
            span,
        }),
    }
}

/// The three arguments of a reader by parts: a path, a position, a count.
fn part_arguments(args: Vec<Value>, function: &str, span: Span) -> Result<(String, i64, i64)> {
    let mut it = args.into_iter();
    match (it.next(), it.next(), it.next()) {
        (Some(Value::String(path)), Some(Value::Int(from)), Some(Value::Int(count))) => {
            Ok((path.to_string(), from, count))
        }
        _ => Err(RuntimeError::Generic {
            message: format!("io::{function}: expected (String, Int, Int)"),
            span,
        }),
    }
}

/// A part read, or why not: the file system's soft `##IO`, or a thrown error.
fn part(result: std::result::Result<Value, Failure>, span: Span) -> Result<Value> {
    match result {
        Ok(v) => Ok(v),
        Err(Failure::Io(m)) => Ok(Value::error(ErrorValue::io(m))),
        Err(Failure::Error(m)) => Err(thrown(m, span)),
    }
}

/// io::read_lines("path", from, count) -> (lines, next) | Error — up to
/// `count` lines from the byte `from`; `next` is where the next line starts,
/// or -1 at the end of the file (D-36).
fn io_read_lines(args: Vec<Value>, span: Span) -> Result<Value> {
    let (path, from, count) = part_arguments(args, "read_lines", span)?;
    part(
        filepart::read_lines(&path, from, count).map(|(lines, next)| {
            let lines = lines.into_iter().map(|l| Value::String(l.into())).collect();
            Value::tuple(vec![Value::array(lines), Value::Int(next)])
        }),
        span,
    )
}

/// io::read_bytes_at("path", from, count) -> (bytes, next) | Error — up to
/// `count` bytes from the byte `from`, one Char each, as `read_bytes` (D-36).
fn io_read_bytes_at(args: Vec<Value>, span: Span) -> Result<Value> {
    let (path, from, count) = part_arguments(args, "read_bytes_at", span)?;
    let read = filepart::read_bytes_at(&path, from, count).and_then(|(bytes, next)| {
        let text = filepart::text_of_bytes(bytes).map_err(Failure::Error)?;
        Ok(Value::tuple(vec![Value::String(text.into()), Value::Int(next)]))
    });
    part(read, span)
}

// --- Registry -------------------------------------------------------------

pub(crate) fn register() -> HashMap<String, Rc<FunctionDef>> {
    let mut m: HashMap<String, Rc<FunctionDef>> = HashMap::new();

    macro_rules! native {
        ($name:literal, $arity:expr, $fn:expr) => {
            m.insert($name.into(), Rc::new(FunctionDef::Native {
                name: $name, arity: $arity, func: $fn,
            }));
        };
    }

    native!("read",   1, io_read);
    native!("write",  2, io_write);
    native!("append", 2, io_append);
    native!("exists", 1, io_exists);
    native!("delete", 1, io_delete);
    native!("list",   1, io_list);
    native!("mkdir",  1, io_mkdir);
    native!("read_bytes",  1, io_read_bytes);
    native!("write_bytes", 2, io_write_bytes);
    native!("read_lines",    3, io_read_lines);
    native!("read_bytes_at", 3, io_read_bytes_at);

    m
}
