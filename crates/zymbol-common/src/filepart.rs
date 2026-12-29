//! Reading a file by parts — `io::read_lines` and `io::read_bytes_at` (D-36) —
//! and the size a whole read asks for before `io::read` and `io::read_bytes`
//! read anything (D-35).
//!
//! A cursor without state. The program keeps the position, a count of bytes
//! from the start of the file; each call opens the file, moves to that
//! position, reads at most `count` lines or bytes, and answers with them and
//! the position the next part starts at — or `-1` when the file has ended.
//! Nothing stays open between two calls, so nothing has to be closed, and a
//! program that stops half way leaves nothing behind. What one call holds is
//! bounded by `count`: a file of any size is read in the memory of one part.
//!
//! Both Rust engines call these, so they give one answer; the browser's
//! engines implement the same rules over their virtual file system.

use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};

/// Why a part could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The file system said no: a soft `##IO` with this text, as `io::read`
    /// gives one — a value the program tests with `$!`.
    Io(String),
    /// A thrown error with this message: an argument out of range, or a
    /// `##Memory` (`crate::errkind` reads the family from the words).
    Error(String),
}

/// What `io::read` says about a file that is not UTF-8, in Rust's words.
pub const NOT_UTF8: &str = "stream did not contain valid UTF-8";

fn io(e: std::io::Error) -> Failure {
    Failure::Io(e.to_string())
}

/// `from` and `count` as the two functions take them: a position of 0 or more,
/// and at least one line or byte.
fn arguments(function: &str, unit: &str, from: i64, count: i64) -> Result<(u64, u64), Failure> {
    if from < 0 {
        return Err(Failure::Error(format!(
            "io::{function}: position {from} is out of range: a position counts bytes from the start of the file, from 0"
        )));
    }
    if count < 1 {
        return Err(Failure::Error(format!(
            "io::{function}: count {count} is out of range: read 1 {unit} or more"
        )));
    }
    Ok((from as u64, count as u64))
}

/// The position a part ends at, or `-1` when it ended with the file.
fn next(end: u64, at_end: bool) -> i64 {
    if at_end { -1 } else { i64::try_from(end).unwrap_or(i64::MAX) }
}

/// `io::read_lines(path, from, count)`: up to `count` lines from the byte
/// `from`, each without its `\n` or `\r\n`, and where the next line starts.
///
/// A last line with no `\n` is a line; a file that ends with `\n` has no empty
/// line after it, as a text editor counts them. A line that is not UTF-8 is
/// the soft `##IO` of `io::read`. A position past the end gives no lines and
/// `-1`. A position the function itself returned is always the start of a
/// line; one written by hand may fall inside a character, and that line is
/// then not UTF-8.
pub fn read_lines(path: &str, from: i64, count: i64) -> Result<(Vec<String>, i64), Failure> {
    let (from, count) = arguments("read_lines", "line", from, count)?;
    let mut file = File::open(path).map_err(io)?;
    file.seek(SeekFrom::Start(from)).map_err(io)?;
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut lines = Vec::new();
    let mut line = Vec::new();
    let mut position = from;
    while (lines.len() as u64) < count {
        line.clear();
        let read = reader.read_until(b'\n', &mut line).map_err(io)?;
        if read == 0 {
            return Ok((lines, -1));
        }
        position += read as u64;
        let mut end = line.len();
        if line[end - 1] == b'\n' {
            end -= 1;
            if end > 0 && line[end - 1] == b'\r' {
                end -= 1;
            }
        }
        // A copy of the exact size: the buffer is reused, and handing it over
        // would keep its spare room in every line.
        let text = std::str::from_utf8(&line[..end]).map_err(|_| Failure::Io(NOT_UTF8.into()))?;
        lines.push(text.to_owned());
        crate::memory::within(lines.len()).map_err(Failure::Error)?;
    }
    let at_end = reader.fill_buf().map_err(io)?.is_empty();
    Ok((lines, next(position, at_end)))
}

/// `io::read_bytes_at(path, from, count)`: up to `count` bytes from the byte
/// `from`, and where the next part starts. The engines turn them into a text
/// with one Char per byte, as `io::read_bytes` does (D-22).
pub fn read_bytes_at(path: &str, from: i64, count: i64) -> Result<(Vec<u8>, i64), Failure> {
    let (from, count) = arguments("read_bytes_at", "byte", from, count)?;
    let mut file = File::open(path).map_err(io)?;
    let size = file.metadata().map_err(io)?.len();
    if from >= size {
        return Ok((Vec::new(), -1));
    }
    let want = count.min(size - from);
    crate::memory::admit(usize::try_from(want).unwrap_or(usize::MAX)).map_err(Failure::Error)?;
    file.seek(SeekFrom::Start(from)).map_err(io)?;
    let mut bytes = Vec::with_capacity(want as usize);
    file.take(want).read_to_end(&mut bytes).map_err(io)?;
    let end = from + bytes.len() as u64;
    Ok((bytes, next(end, end >= size)))
}

/// Before `io::read` or `io::read_bytes` reads a whole file: the `##Memory` it
/// would be, while nothing is allocated yet. Reading it asks for its whole
/// size at once, and a request that alone passes what the program may have
/// can only be refused by ending the process (2026-12-17: a file of 4 GiB
/// under a limit of 1 GiB stopped with status 1 inside `!?`). A file whose
/// size cannot be read is let through: reading it reports why.
pub fn admit_whole(path: &str) -> Result<(), String> {
    match std::fs::metadata(path) {
        Ok(m) if m.is_file() => crate::memory::admit(usize::try_from(m.len()).unwrap_or(usize::MAX)),
        _ => Ok(()),
    }
}

/// A file's bytes as a text of one Char per byte (D-22), with the `##Memory`
/// its size would be. A byte under 0x80 is one byte of UTF-8 and one from
/// 0x80 on is two, so the text is sized before it is built; an ASCII file is
/// already its own text, and its buffer is kept rather than copied.
pub fn text_of_bytes(bytes: Vec<u8>) -> Result<String, String> {
    let high = bytes.iter().filter(|&&b| b >= 0x80).count();
    if high == 0 {
        // Every byte is ASCII, so this is UTF-8 as it is.
        return Ok(String::from_utf8(bytes).expect("ASCII is UTF-8"));
    }
    crate::memory::admit(bytes.len() + high)?;
    Ok(crate::native::text_of(&bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, content: &[u8]) -> String {
        let dir = std::env::temp_dir().join(format!("zymbol-filepart-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, content).unwrap();
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn lines_come_in_parts_and_the_last_part_says_minus_one() {
        let p = file("lines.txt", b"uno\ndos\r\ntres\n\ncinco");
        assert_eq!(read_lines(&p, 0, 2), Ok((vec!["uno".into(), "dos".into()], 9)));
        assert_eq!(read_lines(&p, 9, 2), Ok((vec!["tres".into(), "".into()], 15)));
        assert_eq!(read_lines(&p, 15, 2), Ok((vec!["cinco".into()], -1)));
        // a part that ends exactly with the file says so at once
        assert_eq!(read_lines(&p, 15, 1), Ok((vec!["cinco".into()], -1)));
        assert_eq!(read_lines(&p, 99, 3), Ok((vec![], -1)));
    }

    #[test]
    fn a_final_newline_is_no_empty_line() {
        let p = file("final.txt", b"a\nb\n");
        assert_eq!(read_lines(&p, 0, 10), Ok((vec!["a".into(), "b".into()], -1)));
        assert_eq!(read_lines(&p, 0, 2), Ok((vec!["a".into(), "b".into()], -1)));
        let empty = file("empty.txt", b"");
        assert_eq!(read_lines(&empty, 0, 1), Ok((vec![], -1)));
    }

    #[test]
    fn positions_count_bytes_not_characters() {
        let p = file("utf8.txt", "ñandú\nmás\n".as_bytes());
        assert_eq!(read_lines(&p, 0, 1), Ok((vec!["ñandú".into()], 8)));
        assert_eq!(read_lines(&p, 8, 1), Ok((vec!["más".into()], -1)));
        // a position inside a character is a line that is not UTF-8
        assert_eq!(read_lines(&p, 1, 1), Err(Failure::Io(NOT_UTF8.into())));
    }

    #[test]
    fn bytes_come_in_parts() {
        let p = file("bytes.bin", &[0, 1, 2, 0xFF, 0x80]);
        assert_eq!(read_bytes_at(&p, 0, 2), Ok((vec![0, 1], 2)));
        assert_eq!(read_bytes_at(&p, 2, 2), Ok((vec![2, 0xFF], 4)));
        assert_eq!(read_bytes_at(&p, 4, 2), Ok((vec![0x80], -1)));
        assert_eq!(read_bytes_at(&p, 3, 2), Ok((vec![0xFF, 0x80], -1)));
        assert_eq!(read_bytes_at(&p, 5, 2), Ok((vec![], -1)));
    }

    #[test]
    fn arguments_out_of_range_are_errors_and_a_missing_file_is_soft() {
        let p = file("args.txt", b"x\n");
        assert!(matches!(read_lines(&p, -1, 1), Err(Failure::Error(m)) if m.contains("out of range")));
        assert!(matches!(read_lines(&p, 0, 0), Err(Failure::Error(m)) if m.contains("out of range")));
        assert!(matches!(read_bytes_at(&p, 0, -5), Err(Failure::Error(m)) if m.contains("out of range")));
        assert!(matches!(read_lines("/no/such/file", 0, 1), Err(Failure::Io(_))));
        assert!(matches!(read_bytes_at("/no/such/file", 0, 1), Err(Failure::Io(_))));
    }

    #[test]
    fn bytes_become_one_char_each() {
        assert_eq!(text_of_bytes(b"abc".to_vec()), Ok("abc".into()));
        assert_eq!(text_of_bytes(vec![0x41, 0xFF]), Ok("A\u{FF}".into()));
        let every: Vec<u8> = (0..=255).chain((0..=255).rev()).collect();
        let text = text_of_bytes(every.clone()).unwrap();
        assert_eq!(text, every.iter().map(|&b| char::from(b)).collect::<String>());
        assert_eq!(crate::native::bytes_of(&text), Ok(every));
        assert_eq!(crate::native::bytes_of(""), Ok(vec![]));
        assert_eq!(crate::native::bytes_of("aÿĀ€"), Err('Ā'));
    }
}
