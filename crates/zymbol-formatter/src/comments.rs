//! Comments, put back where they were.
//!
//! A comment never moves in relation to the code (FORMATTER_RULES.md §9): what
//! stood between two tokens stands between the same two afterwards, and only the
//! blanks and line breaks around it are layout. So the visitor writes the code
//! alone, asking [`Comments`] where a comment needs a line of its own, and
//! [`weave`] then puts each one back in its gap, counted in tokens. The gate
//! checks the whole sequence, code and comments, afterwards.
//!
//! Until v0.0.13 the visitor wrote them as it went, each at the nearest boundary of
//! a statement in its line: `a = 1; b = 2 // c` gave the comment to `a`, and
//! the ones of an export block came out under it.

use zymbol_ast::Expr;
use zymbol_lexer::{Lexer, Token, TokenKind};
use zymbol_span::{FileId, Span};

fn is_comment(kind: &TokenKind) -> bool {
    matches!(kind, TokenKind::LineComment(_) | TokenKind::BlockComment(_))
}

/// Neither code nor comment: what the formatter writes in its own way.
fn is_layout(kind: &TokenKind) -> bool {
    matches!(kind, TokenKind::Semicolon | TokenKind::Eof)
}

struct Item {
    from: u32,
    to: u32,
    line: u32,
    /// `//`: nothing can follow it in its line.
    to_the_end: bool,
    /// It is the first or the last of its line.
    at_an_end: bool,
}

/// Where the source has comments and blank lines, for the visitor to ask.
pub struct Comments {
    items: Vec<Item>,
    /// Blank lines, by their number, in order; none from inside a comment.
    blank: Vec<u32>,
}

impl Comments {
    pub fn new(source: &str, tokens: &[Token]) -> Self {
        let found = || tokens.iter().filter(|t| is_comment(&t.kind));
        let items = found()
            .map(|t| {
                let (from, to) = (t.span.start.byte_offset, t.span.end.byte_offset);
                let to_the_end = matches!(t.kind, TokenKind::LineComment(_));
                let before = source[..from as usize].rsplit('\n').next().unwrap_or("");
                let after = source[to as usize..].split('\n').next().unwrap_or("");
                let at_an_end = to_the_end || before.trim().is_empty() || after.trim().is_empty();
                Item { from, to, line: t.span.start.line, to_the_end, at_an_end }
            })
            .collect();
        let mut long = found().filter(|t| t.span.end.line > t.span.start.line).peekable();
        let mut blank = Vec::new();
        for (n, line) in (1u32..).zip(source.lines()) {
            while long.peek().is_some_and(|c| c.span.end.line <= n) {
                long.next();
            }
            if line.trim().is_empty() && !long.peek().is_some_and(|c| c.span.start.line < n) {
                blank.push(n);
            }
        }
        Self { items, blank }
    }

    fn within(&self, from: u32, to: u32) -> impl Iterator<Item = &Item> {
        let first = self.items.partition_point(|c| c.from < from);
        self.items[first..].iter().take_while(move |c| c.to <= to)
    }

    /// Does it hold a comment?
    pub fn inside(&self, span: &Span) -> bool {
        self.within(span.start.byte_offset, span.end.byte_offset).next().is_some()
    }

    /// Does a list hold one that ends or starts a line? Then it is written with
    /// one element in each. Those inside a block or a call of an element do not
    /// count: they have their lines there.
    pub fn opens<'e>(&self, span: &Span, elements: impl Iterator<Item = &'e Expr> + Clone) -> bool {
        let list = |e: &Expr| matches!(e, Expr::ArrayLiteral(_) | Expr::Tuple(_) | Expr::NamedTuple(_));
        self.within(span.start.byte_offset, span.end.byte_offset).any(|c| {
            c.at_an_end
                && !elements.clone().any(|e| {
                    let s = e.span();
                    !list(e) && s.start.byte_offset <= c.from && c.to <= s.end.byte_offset
                })
        })
    }

    /// Must what comes after `a` start a line, because of a comment between the
    /// two? One of `//`, or one in a line of its own.
    pub fn part(&self, a: &Span, b: &Span) -> bool {
        self.within(a.end.byte_offset, b.start.byte_offset).any(|c| c.to_the_end || c.line > a.end.line)
    }

    /// Is there a blank line after `after` and before `before`?
    pub fn blank_between(&self, after: u32, before: u32) -> bool {
        let from = self.blank.partition_point(|&n| n <= after);
        self.blank.get(from).is_some_and(|&n| n < before)
    }
}

/// `formatted`, which has the code of `source` and none of its comments, with
/// each comment in the gap between tokens it had. `None` when the two do not
/// have the same tokens: the gate says which.
pub fn weave(source: &str, tokens: &[Token], formatted: String, unit: &str) -> Option<String> {
    if !tokens.iter().any(|t| is_comment(&t.kind)) {
        return Some(formatted);
    }
    let (out_tokens, _) = Lexer::new(&formatted, FileId(0)).tokenize();
    let code: Vec<&Token> = out_tokens.iter().filter(|t| !is_layout(&t.kind)).collect();
    if tokens.iter().filter(|t| !is_layout(&t.kind) && !is_comment(&t.kind)).count() != code.len() {
        return None;
    }
    let marks = Comments::new(source, tokens);
    let mut w = Weaver { source, marks: &marks, unit, out: String::with_capacity(source.len() + 64) };
    // `at`: how much of `formatted` is written. `k`: how many tokens went by.
    let (mut at, mut k) = (0, 0);
    let mut i = 0;
    while i < tokens.len() {
        if !is_comment(&tokens[i].kind) {
            k += usize::from(!is_layout(&tokens[i].kind));
            i += 1;
            continue;
        }
        // The gap: from the last token of code to the next.
        let first = tokens[..i].iter().rposition(|t| !is_layout(&t.kind)).map_or(0, |p| p + 1);
        let end = i + tokens[i..].iter().position(|t| !is_layout(&t.kind) && !is_comment(&t.kind)).unwrap_or(tokens.len() - i);
        let from = if k == 0 { 0 } else { code[k - 1].span.end.byte_offset as usize };
        let to = code.get(k).map_or(formatted.len(), |t| t.span.start.byte_offset as usize);
        w.out.push_str(formatted.get(at..from)?);
        // A `;` the formatter writes is one that means something: `m[1 ; 2]`.
        let blanks = formatted.get(from..to)?;
        if !blanks.chars().all(|c| c.is_whitespace() || c == ';') {
            return None;
        }
        let line = formatted[..from].rfind('\n').map_or(0, |n| n + 1);
        let gap = Gap {
            before: first.checked_sub(1).map(|p| &tokens[p]),
            after: tokens.get(end).filter(|_| k < code.len()),
            blanks,
            indent: formatted[line..].chars().take_while(|c| *c == ' ' || *c == '\t').collect(),
        };
        w.gap(&gap, &tokens[first..end]);
        at = to;
        i = end;
    }
    w.out.push_str(formatted.get(at..)?);
    while w.out.ends_with("\n\n") {
        w.out.pop();
    }
    if !w.out.ends_with('\n') {
        w.out.push('\n');
    }
    Some(w.out)
}

/// What there is between two tokens of code.
struct Gap<'a> {
    before: Option<&'a Token>,
    after: Option<&'a Token>,
    /// What the formatter wrote there: a space, line breaks, nothing.
    blanks: &'a str,
    /// The indentation of the line `before` is in.
    indent: String,
}

struct Weaver<'a> {
    source: &'a str,
    marks: &'a Comments,
    unit: &'a str,
    out: String,
}

fn opens(t: Option<&Token>) -> bool {
    t.is_some_and(|t| {
        matches!(
            t.kind,
            TokenKind::LBrace | TokenKind::LBracket | TokenKind::LParen | TokenKind::HashLParen
        )
    })
}

fn closes(t: Option<&Token>) -> bool {
    t.is_some_and(|t| matches!(t.kind, TokenKind::RBrace | TokenKind::RBracket | TokenKind::RParen))
}

impl Weaver<'_> {
    fn gap(&mut self, gap: &Gap, between: &[Token]) {
        let breaks = gap.blanks.contains('\n') || gap.before.is_none() || gap.after.is_none();
        let (inner, outer) = self.indents(gap, breaks);
        let comments: Vec<&Token> = between.iter().filter(|t| is_comment(&t.kind)).collect();
        let last = comments[comments.len() - 1];
        let same_line = |a: &Token, b: &Token| a.span.end.line == b.span.start.line;
        let with_next = gap.after.is_some_and(|t| same_line(last, t));
        // After a `;`, in the line of what follows, it is of what follows.
        let of_next = with_next
            && matches!(between[0].kind, TokenKind::Semicolon)
            && comments.windows(2).all(|c| same_line(c[0], c[1]));
        let blank = |a: Option<&Token>, b: &Token| {
            a.is_some_and(|a| self.marks.blank_between(a.span.end.line, b.span.start.line))
        };
        // A blank line the formatter puts and the source does not have goes above
        // the comments that are next to what follows (§5.3).
        let mut owed = gap.blanks.matches('\n').count() > 1
            && !comments.iter().scan(gap.before, |p, c| Some(blank(p.replace(c), c))).any(|b| b)
            && !gap.after.is_some_and(|t| blank(Some(last), t));

        let mut previous = gap.before;
        let mut colon = gap.blanks.contains(';').then(|| {
            between.iter().filter(|t| is_comment(&t.kind) || matches!(t.kind, TokenKind::Semicolon)).position(|t| !is_comment(&t.kind)).unwrap_or(0)
        });
        for (n, &comment) in comments.iter().enumerate() {
            if colon == Some(n) {
                self.semicolon(&inner, previous.filter(|_| n > 0));
                colon = None;
            }
            let trails = previous.is_some_and(|p| same_line(p, comment)) && !(n == 0 && of_next);
            if trails {
                if !(n == 0 && !breaks && matches!(comment.kind, TokenKind::BlockComment(_)) && opens(gap.before) && gap.blanks.is_empty()) {
                    self.out.push(' ');
                }
            } else if previous.is_some() {
                let empty = blank(previous, comment) || std::mem::take(&mut owed);
                self.line(&inner, empty);
            }
            self.comment(comment, trails);
            previous = Some(comment);
        }

        if colon.is_some() {
            self.semicolon(&inner, previous);
            self.out.push(' ');
            return;
        }

        let Some(after) = gap.after else {
            self.out.push('\n');
            return;
        };
        let alone = previous.is_some_and(|p| p.span.start.line > gap.before.map_or(0, |b| b.span.end.line)) || of_next;
        let to_the_end = matches!(last.kind, TokenKind::LineComment(_));
        if to_the_end || (breaks && !(with_next && alone)) || (!with_next && alone) {
            let empty = !closes(gap.after) && breaks && (blank(Some(last), after) || owed);
            self.line(&outer, empty);
        } else if !(closes(gap.after) || matches!(after.kind, TokenKind::Comma)) {
            self.out.push(' ');
        }
    }

    /// The `;` between two paths, which cannot go behind a `//`.
    fn semicolon(&mut self, indent: &str, comment: Option<&Token>) {
        if comment.is_some_and(|c| matches!(c.kind, TokenKind::LineComment(_))) {
            self.line(indent, false);
        } else {
            self.out.push(' ');
        }
        self.out.push(';');
    }

    /// The indentation of a comment with a line of its own, and of what follows.
    fn indents(&self, gap: &Gap, breaks: bool) -> (String, String) {
        let deeper = |i: &str| format!("{i}{}", self.unit);
        if breaks {
            let after = gap.blanks.rsplit('\n').next().unwrap_or("").to_string();
            let inner = if closes(gap.after) { deeper(&after) } else { after.clone() };
            return (inner, after);
        }
        // One line, that the comment parts in two.
        if closes(gap.after) {
            return (deeper(&gap.indent), gap.indent.clone());
        }
        let level = gap.before.is_some_and(|t| matches!(t.kind, TokenKind::RBrace));
        let indent = if level { gap.indent.clone() } else { deeper(&gap.indent) };
        (indent.clone(), indent)
    }

    fn line(&mut self, indent: &str, empty: bool) {
        self.out.push_str(if empty { "\n\n" } else { "\n" });
        self.out.push_str(indent);
    }

    /// As it was written. One of several lines moves with its first (§9.3).
    fn comment(&mut self, t: &Token, trails: bool) {
        let text = &self.source[t.span.start.byte_offset as usize..t.span.end.byte_offset as usize];
        let before = &self.source[..t.span.start.byte_offset as usize];
        let old = before.rsplit('\n').next().unwrap_or("").chars().count();
        let new = self.out.rsplit('\n').next().unwrap_or("").chars().count();
        let last = text.matches('\n').count();
        for (n, line) in text.split('\n').enumerate() {
            if n == 0 {
                self.out.push_str(line);
                continue;
            }
            self.out.push('\n');
            let rest = line.trim_start_matches(' ');
            let had = line.len() - rest.len();
            if rest.trim().is_empty() && n < last {
                continue;
            }
            // Behind code there is no margin to keep: it only moves as much as its start.
            let has = if trails { (had + new).saturating_sub(old) } else { had.saturating_sub(old) + new };
            self.out.extend(std::iter::repeat_n(' ', has));
            self.out.push_str(rest);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::format;

    /// The formatter puts blanks and line breaks and nothing else: without them,
    /// and without the `;` that parts two statements, both are the same letters.
    fn becomes(source: &str, expected: &str) {
        let letters = |t: &str| t.chars().filter(|c| !c.is_whitespace() && *c != ';').collect::<String>();
        let out = format(source).unwrap_or_else(|e| panic!("{e}\n{source}"));
        assert_eq!(out, expected);
        assert_eq!(letters(&out), letters(source));
        assert_eq!(format(&out).unwrap(), out, "a second time it changes");
    }
    fn stays(source: &str) {
        becomes(source, source);
    }

    #[test]
    fn at_the_end_of_its_line_it_stays_there() {
        becomes("a = 1; b = 2 // c\n", "a = 1\nb = 2 // c\n");
        becomes("a = 1; /* b */ b = 2\n", "a = 1\n/* b */ b = 2\n");
        becomes("x=5   // c\n", "x = 5 // c\n");
        stays("f(a) { <~ a } // d\n");
        stays("@ i:1..2 { // d\n    >> i ¶\n}\n");
        stays(">> 1 ¶ // c\n>> 2 \\\\ // d\n>> 3 // e\n¶\n");
        stays("x = 1\n? x == 1 {\n    >> \"a\" ¶\n} // yes\n_ {\n    >> \"b\" ¶\n} // no\n");
    }

    #[test]
    fn in_front_of_the_code_it_stays_there() {
        stays("/* c */ a = 1\n>> a ¶\n");
        stays("x = 1 /* c */ + 2\ny = f(/* d */ 1, 2 /* e */)\n");
    }

    #[test]
    fn between_the_names_of_an_export_block() {
        stays("# m {\n    #> {\n        f // the first\n        // about g\n        g\n        // the last\n    }\n    f(a) { <~ a }\n\n    g(a) { <~ a }\n}\n");
    }

    #[test]
    fn between_the_elements_of_a_table() {
        stays("t = [\n    1, // one\n    // about two\n    2 // two\n]\n");
        stays("d = #(\n    a: 1, // the a\n    b: 2\n    // no more\n)\n");
        stays("t = [1, /* two */ 2]\n");
        stays("?? x {\n    1 => \"a\" // one\n    // the rest\n    _ => \"b\"\n}\n");
    }

    #[test]
    fn between_the_arguments_of_a_call_and_not_inside_one() {
        stays("x = f(\n    1, // one\n    2 // two\n)\n");
        stays("x = f(1, y -> {\n    // about y\n    <~ y\n}, 2)\n");
        stays("t = [\n    [\n        1, // one\n        2\n    ],\n    [3]\n]\n");
        stays(">> \"a\" f(1, // one\n    2) ¶\n");
    }

    #[test]
    fn next_to_a_function_it_goes_with_it() {
        let out = "x = 1\n\n// Adds one\n// and no more\nf(a) { <~ a + 1 }\n\n>> f(x) ¶\n";
        becomes("x = 1\n// Adds one\n// and no more\nf(a) { <~ a + 1 }\n>> f(x) ¶\n", out);
        becomes("x = 1\n\n// Adds one\n// and no more\nf(a) { <~ a + 1 }\n>> f(x) ¶\n", out);
        // Written apart, it stays apart.
        stays("x = 1\n// about x\n\nf(a) { <~ a + 1 }\n");
        stays("x = 1 // about x\n\nf(a) { <~ a + 1 }\n");
    }

    #[test]
    fn alone_in_a_file_or_at_its_ends() {
        stays("// a\n");
        stays("// a\n\n// b\nx = 1\n\n// c\n");
        stays("f() {\n    // nothing yet\n}\n");
    }

    #[test]
    fn one_of_several_lines_moves_with_its_first() {
        becomes("? 1 == 1 {\n/*\n * a\n\n b */\nx = 1\n}\n", "? 1 == 1 {\n    /*\n     * a\n\n     b */\n    x = 1\n}\n");
        becomes("x=5 /* a\n       b */\n", "x = 5 /* a\n         b */\n");
    }

    #[test]
    fn what_was_written_and_is_no_token_stays_too() {
        becomes(">> #.२|3.14159| ¶\n", ">> #.२|3.14159| ¶\n");
        becomes("\u{feff}x=1\n", "\u{feff}x = 1\n");
    }

    #[test]
    fn between_two_paths_the_semicolon_stays() {
        stays("x = m[1 ; // one\n    2]\n");
        stays("x = m[1 // one\n    ; 2]\n");
        stays("x = m[1 /* one */ ; /* two */ 2]\n");
    }

    #[test]
    fn what_is_one_token_is_as_it_was_written() {
        stays("x = </ ./a.zy   one\n  \"two three\" />\n");
        stays("<< \"a\nb\\'c\" s\n");
        stays("й = 1 /* a\n         b */\n");
        stays("x = (a -> {\n    // c\n    <~ a\n})(4)\n");
    }

    #[test]
    fn it_adds_no_parentheses() {
        stays("x = 1\n>> x#?[1] ¶\n>> (x#?)[1] ¶\n");
        stays("m = [[1, 2], [3, 4]]\n>> m[[1, 2]] ¶\n>> m[1 ; 2] ¶\n>> m[[1>1..2]] ¶\n");
        stays("s = 1 + 2 3 * 4\nt = (1 + 2) * 3 - (4 - 5)\nu = 2 ^ 3 ^ 2\n");
    }
}
