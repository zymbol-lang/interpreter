//! `std/web` — a web service: a program that is asked over HTTP and answers
//! (`zymbol-design/WEB_SERVICES.md`).
//!
//! **The program is one thread and asks for its next request**, with a limit of
//! time. A few threads of the host (`server::Worker`) have the connections, thousands
//! each: they read what comes, hand it over whole and write the answer. What is
//! not a request a program can answer never reaches it: they answer by
//! themselves (`server::Refusal`, D-22).

#[cfg(not(target_family = "wasm"))]
mod server;

#[cfg(not(target_family = "wasm"))]
pub use server::{call, make_room};

/// `(name, arity)` of every function; a negative arity is variadic.
pub const FUNCTIONS: &[(&str, i8)] = &[
    ("listen", 3),
    ("next", 2),
    ("reply", -1),
    ("reply_json", -1),
    ("reply_bytes", -1),
    ("body_bytes", 2),
    ("close", 1),
];

/// Nobody can be listened to from WebAssembly, and `mio` does not build there.
#[cfg(target_family = "wasm")]
pub fn call(_name: &str, _args: Vec<crate::native::Arg>) -> crate::native::Outcome {
    Ok(crate::native::Answer::Soft("Network", "a server cannot listen here".to_string()))
}
