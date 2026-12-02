//! SPICE decks as text: logical lines, and what a model file defines
//! (subcircuits and model cards), includes and library sections. Bytes
//! are read as Latin-1, so every file reads whatever its encoding, and
//! the same bytes always give the same text. Names compare ASCII
//! case-insensitively, as SPICE's do.

/// One logical line: its first physical line (from 1) and its text, its
/// `+` continuations joined with single spaces and comments removed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub number: usize,
    pub text: String,
}

/// Each byte as its Latin-1 character.
pub fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| b as char).collect()
}

/// `s` without its inline comment: `;` anywhere, and `$` at the start or
/// after a space or tab (ngspice's and PSpice's), outside double quotes.
fn strip_inline(s: &str) -> &str {
    let mut after_space = true;
    let mut quoted = false;
    for (i, c) in s.bytes().enumerate() {
        if c == b'"' {
            quoted = !quoted;
        }
        if !quoted && (c == b';' || (c == b'$' && after_space)) {
            return &s[..i];
        }
        after_space = c == b' ' || c == b'\t';
    }
    s
}

/// The logical lines of a deck. Lines starting `*` are comments, and blank
/// lines are skipped. A `+` line continues the logical line before it, or
/// is a line of its own when there is none.
pub fn lines(bytes: &[u8]) -> Vec<Line> {
    let text = latin1(bytes);
    let mut out: Vec<Line> = Vec::new();
    for (i, raw) in text.split('\n').enumerate() {
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        let t = raw.trim_start();
        if t.starts_with('*') {
            continue;
        }
        let t = strip_inline(t).trim_end();
        if let Some(rest) = t.strip_prefix('+')
            && let Some(last) = out.last_mut()
        {
            let rest = rest.trim();
            if !rest.is_empty() {
                last.text.push(' ');
                last.text.push_str(rest);
            }
            continue;
        }
        if !t.is_empty() {
            out.push(Line {
                number: i + 1,
                text: t.to_owned(),
            });
        }
    }
    out
}

#[cfg(test)]
mod line_tests {
    use super::*;

    fn texts(b: &[u8]) -> Vec<(usize, String)> {
        lines(b).into_iter().map(|l| (l.number, l.text)).collect()
    }

    #[test]
    fn comments_continuations_and_line_ends() {
        let deck = b"* a title-like comment\r\n.subckt A 1 2 ; trailing\r\n+ 3\n\n  * indented comment\n+ 4 $ pspice comment\nR1 1 2 10k$notacomment\n";
        assert_eq!(
            texts(deck),
            [
                (2, ".subckt A 1 2 3 4".to_owned()),
                (7, "R1 1 2 10k$notacomment".to_owned()),
            ]
        );
    }

    #[test]
    fn every_byte_reads_as_latin1() {
        let deck = [
            b'.', b'm', b'o', b'd', b'e', b'l', b' ', 0xb5, b'X', b' ', b'D',
        ];
        assert_eq!(texts(&deck), [(1, ".model \u{b5}X D".to_owned())]);
        assert_eq!(lines(&[0xff, 0xfe, 0x00]).len(), 1);
    }

    #[test]
    fn a_semicolon_inside_quotes_is_text() {
        assert_eq!(
            texts(b".include \"a;b.lib\" ; c\n"),
            [(1, ".include \"a;b.lib\"".to_owned())]
        );
    }
}
