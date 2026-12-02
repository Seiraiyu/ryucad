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

/// A subcircuit a file defines at its top level.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Subckt {
    pub name: String,
    /// Its ports in order, as written.
    pub ports: Vec<String>,
    pub line: usize,
    /// The `.lib` section it is in, if any.
    pub section: Option<String>,
}

/// A `.model` card a file defines at its top level.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelCard {
    pub name: String,
    /// Its type, lower-cased (`d`, `npn`, `nmos`, `ako:x` …).
    pub kind: String,
    pub line: usize,
    pub section: Option<String>,
}

/// An `.include`, or a `.lib <file> <section>` (with `section`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Include {
    pub path: String,
    pub section: Option<String>,
    pub line: usize,
    /// The section it is written in, if any: it is followed only when
    /// that section is.
    pub within: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub line: usize,
    pub message: String,
}

/// What a file defines, includes and lacks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Deck {
    pub subckts: Vec<Subckt>,
    pub models: Vec<ModelCard>,
    pub includes: Vec<Include>,
    /// The first line of an encrypted block, if the file has one.
    pub encrypted: Option<usize>,
    pub problems: Vec<Problem>,
}

impl Deck {
    pub fn subckt(&self, name: &str) -> Option<&Subckt> {
        self.subckts
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case(name))
    }
}

/// Where an encrypted block starts, by the markers known: `$CDNENCSTART`
/// (PSpice and Cadence) and a line holding `LTspice Encrypted File`.
fn encrypted_at(bytes: &[u8]) -> Option<usize> {
    latin1(bytes).split('\n').enumerate().find_map(|(i, l)| {
        let t = l.trim();
        let marked = t.eq_ignore_ascii_case("$CDNENCSTART")
            || t.to_ascii_lowercase().contains("ltspice encrypted file");
        marked.then_some(i + 1)
    })
}

/// `s` without one pair of surrounding quotes.
fn unquote(s: &str) -> &str {
    let s = s.trim();
    for q in ['"', '\''] {
        if let Some(inner) = s.strip_prefix(q).and_then(|r| r.strip_suffix(q)) {
            return inner;
        }
    }
    s
}

fn problem(d: &mut Deck, line: usize, message: &str) {
    d.problems.push(Problem {
        line,
        message: message.to_owned(),
    });
}

/// Reads what a deck defines. Never fails: what doesn't read is a
/// problem with its line.
pub fn read(bytes: &[u8]) -> Deck {
    let mut d = Deck {
        encrypted: encrypted_at(bytes),
        ..Deck::default()
    };
    let mut depth = 0usize;
    let mut opened: Vec<usize> = Vec::new();
    let mut section: Option<String> = None;
    for l in lines(bytes) {
        let mut words = l.text.split_whitespace();
        let Some(head) = words.next() else { continue };
        let head = head.to_ascii_lowercase();
        match head.as_str() {
            ".end" => break,
            ".subckt" => {
                let Some(name) = words.next() else {
                    problem(&mut d, l.number, ".subckt without a name");
                    continue;
                };
                depth += 1;
                opened.push(l.number);
                if depth > 1 {
                    continue;
                }
                let ports = words
                    .take_while(|w| {
                        let lw = w.to_ascii_lowercase();
                        !w.contains('=')
                            && !lw.starts_with("params:")
                            && !lw.starts_with("optional:")
                    })
                    .map(str::to_owned)
                    .collect();
                d.subckts.push(Subckt {
                    name: name.to_owned(),
                    ports,
                    line: l.number,
                    section: section.clone(),
                });
            }
            ".ends" => {
                if depth == 0 {
                    problem(&mut d, l.number, ".ends without a .subckt");
                } else {
                    depth -= 1;
                    opened.pop();
                }
            }
            ".model" => {
                let name = words.next();
                // The type may be glued to its parameters: `D(IS=1n)`.
                let kind = words
                    .next()
                    .map(|w| w.split('(').next().unwrap_or("").to_ascii_lowercase())
                    .filter(|k| !k.is_empty());
                match (name, kind) {
                    (Some(n), Some(k)) if depth == 0 => d.models.push(ModelCard {
                        name: n.to_owned(),
                        kind: k,
                        line: l.number,
                        section: section.clone(),
                    }),
                    (Some(_), Some(_)) => {}
                    _ => problem(&mut d, l.number, ".model without a name and a type"),
                }
            }
            ".include" | ".inc" | ".incl" => {
                let rest = l.text[head.len()..].trim();
                if rest.is_empty() {
                    problem(&mut d, l.number, ".include without a file");
                } else {
                    d.includes.push(Include {
                        path: unquote(rest).to_owned(),
                        section: None,
                        line: l.number,
                        within: section.clone(),
                    });
                }
            }
            ".lib" => {
                let args: Vec<&str> = words.collect();
                match args.as_slice() {
                    [name] => section = Some((*name).to_owned()),
                    [file, sect, ..] => d.includes.push(Include {
                        path: unquote(file).to_owned(),
                        section: Some((*sect).to_owned()),
                        line: l.number,
                        within: section.clone(),
                    }),
                    [] => problem(&mut d, l.number, ".lib without a file or a section"),
                }
            }
            ".endl" => {
                let closed = section.take();
                if closed.is_none() {
                    problem(&mut d, l.number, ".endl without a .lib section");
                }
            }
            _ => {}
        }
    }
    for line in opened {
        problem(&mut d, line, ".subckt without its .ends");
    }
    d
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

#[cfg(test)]
mod read_tests {
    use super::*;

    const OPAMP: &[u8] = b"* RYU_OPAMP: a macromodel written for ryueda's tests\n\
.SUBCKT RYU_OPAMP in+ in- vcc vee out PARAMS: GAIN=1e5\n\
.model DLIM D(IS=1e-14)\n\
E1 out 0 in+ in- {GAIN}\n\
.ENDS RYU_OPAMP\n\
.model D1N4148 D(IS=2.52n RS=0.568 N=1.752)\n\
.model Q2N3904 NPN (IS=6.734f BF=416.4)\n\
.include \"ryu_parts.lib\"\n\
.lib corners.lib TT\n\
.lib FF\n\
.model QFAST npn\n\
.endl\n";

    #[test]
    fn what_a_file_defines() {
        let d = read(OPAMP);
        assert_eq!(d.subckts.len(), 1);
        assert_eq!(d.subckts[0].name, "RYU_OPAMP");
        assert_eq!(d.subckts[0].ports, ["in+", "in-", "vcc", "vee", "out"]);
        assert_eq!(d.subckts[0].line, 2);
        let models: Vec<(&str, &str, Option<&str>)> = d
            .models
            .iter()
            .map(|m| (m.name.as_str(), m.kind.as_str(), m.section.as_deref()))
            .collect();
        // DLIM is the subcircuit's own, so it isn't the file's.
        assert_eq!(
            models,
            [
                ("D1N4148", "d", None),
                ("Q2N3904", "npn", None),
                ("QFAST", "npn", Some("FF"))
            ]
        );
        let inc: Vec<(&str, Option<&str>)> = d
            .includes
            .iter()
            .map(|i| (i.path.as_str(), i.section.as_deref()))
            .collect();
        assert_eq!(inc, [("ryu_parts.lib", None), ("corners.lib", Some("TT"))]);
        assert!(d.encrypted.is_none());
        assert!(d.problems.is_empty(), "{:?}", d.problems);
        assert!(d.subckt("ryu_opamp").is_some());
    }

    #[test]
    fn broken_structure_is_a_problem_never_a_panic() {
        let d = read(b".ends\n.subckt\n.model X\n.subckt B 1\n.endl\n.include\n");
        let lines: Vec<usize> = d.problems.iter().map(|p| p.line).collect();
        assert_eq!(lines, [1, 2, 3, 5, 6, 4]);
    }

    #[test]
    fn encrypted_files_say_where() {
        let d = read(b"* PSpice model\n$CDNENCSTART\n0123abcd\n$CDNENCFINISH\n");
        assert_eq!(d.encrypted, Some(2));
        let d = read(b"* LTspice Encrypted File\n.subckt X 1 2\n.ends\n");
        assert_eq!(d.encrypted, Some(1));
    }

    #[test]
    fn end_stops_reading() {
        let d = read(b".model A D\n.end\n.model B D\n");
        assert_eq!(d.models.len(), 1);
    }
}
