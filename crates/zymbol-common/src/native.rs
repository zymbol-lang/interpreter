//! What a module of `std/` written once for the two Rust engines takes and
//! gives: `std/proc`, `std/web` and `std/net`. Each engine turns its values into
//! [`Arg`]s and an [`Answer`] into a value, in one place, and nothing else.

/// An argument, as either engine hands it over.
#[derive(Debug, Clone, PartialEq)]
pub enum Arg {
    Text(String),
    Int(i64),
    Float(f64),
    /// An array whose every element is a String or a Char. The empty one too.
    Texts(Vec<String>),
    /// An array whose every element is a tuple `(String, String)`.
    Pairs(Vec<(String, String)>),
    /// A dictionary with an Int under `id`, which is all a request is asked for
    /// when it comes back.
    Numbered(i64),
    /// Anything else.
    Other,
}

/// What a function gives back.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    Unit,
    Bool(bool),
    Int(i64),
    Float(f64),
    /// A text; bytes are one of Chars 0x00–0xFF (D-22 of v0.0.12).
    Text(String),
    /// A dictionary, in this order.
    Dict(Vec<(String, Answer)>),
    /// A soft error, of this kind and with this message.
    Soft(&'static str, String),
}

/// The program's own mistake: raised. What fails outside it is [`Answer::Soft`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hard(pub String);

pub type Outcome = Result<Answer, Hard>;

pub fn hard<T>(message: impl Into<String>) -> Result<T, Hard> {
    Err(Hard(message.into()))
}

/// The bytes a text of bytes holds, or the first Char that is none.
pub fn bytes_of(text: &str) -> Result<Vec<u8>, char> {
    let mut bytes = Vec::with_capacity(text.len());
    for c in text.chars() {
        bytes.push(u8::try_from(c).map_err(|_| c)?);
    }
    Ok(bytes)
}

/// Bytes as a program holds them: one Char 0x00–0xFF each.
pub fn text_of(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| char::from(b)).collect()
}

/// `f` once this process exits, by any way but a signal.
pub fn at_exit(f: extern "C" fn()) {
    #[cfg(unix)]
    // SAFETY: atexit(3) with a function that lives as long as the program.
    unsafe {
        libc::atexit(f);
    }
    #[cfg(windows)]
    {
        unsafe extern "C" {
            fn atexit(f: extern "C" fn()) -> i32;
        }
        // SAFETY: the C runtime's own, with the same promise.
        unsafe {
            atexit(f);
        }
    }
    #[cfg(not(any(unix, windows)))]
    let _ = f;
}
