//! A file's bytes as a text of bytes (D-22, decided 2026-11-24).
//!
//! Zymbol has no bytes type, and needs none: a byte is a `Char` from `0x00` to
//! `0xFF`, which is how the language already writes one — `0x01` is the byte
//! Ctrl+A sends, `|n|` builds one from a number and `#|c|` reads it back. So
//! `io::read_bytes` gives a String with one character per byte, U+0000–U+00FF,
//! and `io::write_bytes` writes each character back as that byte: the round
//! trip returns the bytes it was given. ZyBF settled the same question for its
//! tape the same way (GAP-BF-001, GLB-109).

/// Each byte as the character of that code.
pub fn text_of(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| char::from(b)).collect()
}

/// Each character as one byte, or the first that is no byte.
pub fn bytes_of(text: &str) -> Result<Vec<u8>, char> {
    text.chars().map(|c| u8::try_from(c).map_err(|_| c)).collect()
}

/// What `io::write_bytes` says about a character that is no byte. "out of
/// range" makes it a `##Range` (`zymbol_common::errkind`), as `|n|` is for
/// a code with no character.
pub fn not_a_byte(c: char) -> String {
    format!(
        "io::write_bytes: '{}' is U+{:04X}, out of range for a byte: a byte is a Char from 0x00 to 0xFF",
        c, c as u32
    )
}

/// The same refusal from `text::from_utf8`. A whole template of its own, not a
/// `{function}` filled in: the message inventory reads the literal.
pub fn not_a_byte_from_utf8(c: char) -> String {
    format!(
        "text::from_utf8: '{}' is U+{:04X}, out of range for a byte: a byte is a Char from 0x00 to 0xFF",
        c, c as u32
    )
}

/// `text::utf8(s)` (C-2): the bytes UTF-8 writes `s` with, as a text of bytes —
/// what `io::write` would put in a file, without the file.
pub fn utf8_of(s: &str) -> String {
    text_of(s.as_bytes())
}

/// Why a text of bytes is not a text.
#[derive(Debug, PartialEq, Eq)]
pub enum FromUtf8Error {
    /// A character past `0xFF`: no byte at all, a `##Range` (as in `io::write_bytes`).
    NotAByte(char),
    /// Bytes, but not UTF-8: the first `valid` of them were. Data from outside,
    /// so a soft `##IO`, as `io::read` gives for the same file.
    Invalid { valid: usize },
}

/// `text::from_utf8(b)` (C-2): the text a text of bytes encodes in UTF-8.
pub fn from_utf8(bytes: &str) -> Result<String, FromUtf8Error> {
    let raw = bytes_of(bytes).map_err(FromUtf8Error::NotAByte)?;
    String::from_utf8(raw).map_err(|e| FromUtf8Error::Invalid { valid: e.utf8_error().valid_up_to() })
}

/// The words of the soft `##IO` `text::from_utf8` gives back. It counts the
/// bytes that were UTF-8 instead of naming a position, so it reads the same
/// whatever an index starts at.
pub fn not_utf8(valid: usize) -> String {
    format!("text::from_utf8: not UTF-8 after {valid} valid bytes")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_byte_goes_there_and_back() {
        let all: Vec<u8> = (0..=255).collect();
        let t = text_of(&all);
        assert_eq!(t.chars().count(), 256);
        assert_eq!(bytes_of(&t), Ok(all));
        assert_eq!(bytes_of("a\u{3042}"), Err('\u{3042}'));
    }

    #[test]
    fn utf8_goes_there_and_back() {
        let b = utf8_of("こ🌕");
        assert_eq!(b, "\u{E3}\u{81}\u{93}\u{F0}\u{9F}\u{8C}\u{95}");
        assert_eq!(from_utf8(&b), Ok("こ🌕".to_string()));
        assert_eq!(from_utf8(""), Ok(String::new()));
        // A lone continuation byte, a cut sequence, a surrogate, an overlong.
        assert_eq!(from_utf8("ab\u{80}"), Err(FromUtf8Error::Invalid { valid: 2 }));
        assert_eq!(from_utf8("\u{E3}\u{81}"), Err(FromUtf8Error::Invalid { valid: 0 }));
        assert_eq!(from_utf8("\u{ED}\u{A0}\u{80}"), Err(FromUtf8Error::Invalid { valid: 0 }));
        assert_eq!(from_utf8("\u{C0}\u{80}"), Err(FromUtf8Error::Invalid { valid: 0 }));
        assert_eq!(from_utf8("a\u{3042}"), Err(FromUtf8Error::NotAByte('\u{3042}')));
    }
}
