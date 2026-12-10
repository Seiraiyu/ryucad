//! SPICE text into a `Circuit` (ryueda 12.B): the ngspice and PSpice
//! common subset, kept as written. Subcircuits stay definitions,
//! parameters and values stay expressions, models stay cards;
//! `flatten` expands and evaluates them. Names are lower-cased, as
//! SPICE compares them case-insensitively.
//!
//! The first refusal is returned: `Error::Parse` for a line that doesn't
//! read, `Error::Unsupported` for what the engine doesn't take,
//! `Error::Undefined` for a file or library section the caller doesn't
//! have, `Error::Encrypted` for an encrypted file. A refusal inside an
//! included file has that file's line, and names the file in its text
//! (`"a.lib: R1 has no value"`), since `Error` has no field for it.

use crate::Error;
use crate::analysis::{AcScale, AcSweep, Analysis, DcSweep, TranSpec};
use crate::deck;
use crate::expr::{self, Binary, Expr, Func};

/// The caller's files: the bytes of a path, and the library section
/// asked for, if any.
pub type Include<'a> = dyn Fn(&str, Option<&str>) -> Option<Vec<u8>> + 'a;

/// How to read a text.
pub struct ParseOptions<'a> {
    /// The first line is a title (a netlist); else it is read like any
    /// other (a model file).
    pub title: bool,
    /// The bytes of `.include path` (`section` `None`) or of the file
    /// `.lib path section` names; `None` when the caller has no such file.
    pub include: &'a Include<'a>,
}

/// A text as written: its definitions, analyses and options.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Circuit {
    /// The first line of a netlist; empty for a model file.
    pub title: String,
    /// The top level's elements, in the order written.
    pub elements: Vec<Element>,
    pub models: Vec<Model>,
    pub subckts: Vec<Subckt>,
    /// The top level's `.param`s, in the order written.
    pub params: Vec<Param>,
    /// Each analysis with its line.
    pub analyses: Vec<(Analysis, usize)>,
    /// `.options` as written: `name=value` pairs, a bare flag as 1, and
    /// `name=word` (`method=gear`) as the pair `("method=gear", 1.0)`.
    /// The simulator applies the ones it knows.
    pub options: Vec<(String, f64)>,
    /// `.temp`, °C.
    pub temp: Option<f64>,
    /// What was read and skipped: output commands (`.print`, `.save` …)
    /// as `Error::Unsupported`, never a refusal.
    pub warnings: Vec<Error>,
}

/// An element line.
#[derive(Clone, Debug, PartialEq)]
pub struct Element {
    /// Lower-case, as written: `r1`.
    pub name: String,
    pub line: usize,
    /// The included file it was read from; `None` for the text itself.
    pub file: Option<String>,
    /// Its nodes, lower-case, in SPICE's order for its kind (for `X` the
    /// ports; for `Q` collector, base and emitter, the substrate being
    /// decided in `flatten`).
    pub nodes: Vec<String>,
    pub kind: ElementKind,
}

/// An independent source's values as written.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Source {
    pub dc: Option<Expr>,
    /// Magnitude and phase in degrees; `ac` alone is magnitude 1.
    pub ac: Option<(Expr, Option<Expr>)>,
    pub wave: Option<WaveSpec>,
}

/// A transient waveform's kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaveKind {
    Pulse,
    Sin,
    Exp,
    Pwl,
}

/// A waveform as written: its arguments in order.
#[derive(Clone, Debug, PartialEq)]
pub struct WaveSpec {
    pub kind: WaveKind,
    pub args: Vec<Expr>,
}

/// A MOSFET's instance values as written.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MosValues {
    pub l: Option<Expr>,
    pub w: Option<Expr>,
    pub ad: Option<Expr>,
    pub as_: Option<Expr>,
    pub pd: Option<Expr>,
    pub ps: Option<Expr>,
    pub nrd: Option<Expr>,
    pub nrs: Option<Expr>,
    pub m: Option<Expr>,
}

/// What an element is, with its values as written. Model, source,
/// inductor and subcircuit names are lower-case. (Sources are the
/// largest kind; elements are read once, so they aren't boxed.)
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq)]
pub enum ElementKind {
    R {
        r: Expr,
    },
    C {
        c: Expr,
        ic: Option<Expr>,
    },
    L {
        l: Expr,
        ic: Option<Expr>,
    },
    K {
        l1: String,
        l2: String,
        k: Expr,
    },
    V(Source),
    I(Source),
    /// Nodes `p n cp cn`.
    E {
        gain: Expr,
    },
    /// Nodes `p n cp cn`.
    G {
        gain: Expr,
    },
    F {
        vname: String,
        gain: Expr,
    },
    H {
        vname: String,
        gain: Expr,
    },
    /// `B`, and `E`/`G` written with `VALUE`, `TABLE` or `POLY`, and
    /// `F`/`H` with `POLY`: the same function as a behavioural source.
    B {
        voltage: bool,
        expr: Expr,
    },
    D {
        model: String,
        area: Option<Expr>,
        off: bool,
        ic: Option<Expr>,
    },
    /// `words`: what follows the three nodes up to `off` or a
    /// `name=value`: `[substrate] model [area]`, decided by `flatten`.
    Q {
        words: Vec<String>,
        area: Option<Expr>,
        off: bool,
    },
    /// Nodes `d g s b`.
    M {
        model: String,
        values: MosValues,
        off: bool,
    },
    /// Nodes `p n cp cn`.
    S {
        model: String,
        on: Option<bool>,
    },
    W {
        vname: String,
        model: String,
        on: Option<bool>,
    },
    /// Nodes `a1 b1 a2 b2`.
    T {
        z0: Expr,
        td: Option<Expr>,
        f: Option<Expr>,
        nl: Option<Expr>,
    },
    X {
        subckt: String,
        params: Vec<(String, Expr)>,
    },
}

/// A `.model` card.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    /// Lower-case.
    pub name: String,
    /// Lower-case: `d`, `npn`, `nmos` …
    pub kind: String,
    /// Lower-case names, in the order written.
    pub params: Vec<(String, Expr)>,
    pub line: usize,
    pub file: Option<String>,
}

/// A `.subckt` definition with what it holds.
#[derive(Clone, Debug, PartialEq)]
pub struct Subckt {
    /// Lower-case.
    pub name: String,
    /// Lower-case, in order.
    pub ports: Vec<String>,
    /// Its parameters' defaults (`params: k=v`), in order.
    pub defaults: Vec<(String, Expr)>,
    pub elements: Vec<Element>,
    pub models: Vec<Model>,
    pub subckts: Vec<Subckt>,
    pub params: Vec<Param>,
    pub line: usize,
    pub file: Option<String>,
}

/// A `.param` assignment.
#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    /// Lower-case.
    pub name: String,
    pub value: Expr,
    pub line: usize,
    pub file: Option<String>,
}

/// One word of a line, and where it starts in the line's text.
#[derive(Clone, Debug, PartialEq)]
struct Tok {
    text: String,
    at: usize,
}

impl Tok {
    fn lower(&self) -> String {
        self.text.to_ascii_lowercase()
    }

    fn is(&self, s: &str) -> bool {
        self.text.eq_ignore_ascii_case(s)
    }
}

/// A line's words. Whitespace and commas separate; `=`, `(` and `)` are
/// words of their own; `{…}` (nested), `'…'` and `"…"` are one word
/// each, their delimiters kept.
fn tokens(text: &str) -> Vec<Tok> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_whitespace() || c == b',' {
            i += 1;
            continue;
        }
        let start = i;
        if c == b'=' || c == b'(' || c == b')' {
            i += 1;
        } else if c == b'{' {
            let mut depth = 0;
            while i < b.len() {
                if b[i] == b'{' {
                    depth += 1;
                } else if b[i] == b'}' {
                    depth -= 1;
                    if depth == 0 {
                        i += 1;
                        break;
                    }
                }
                i += 1;
            }
        } else if c == b'\'' || c == b'"' {
            i += 1;
            while i < b.len() && b[i] != c {
                i += 1;
            }
            i = (i + 1).min(b.len());
        } else {
            while i < b.len() {
                let d = b[i];
                if d.is_ascii_whitespace() || matches!(d, b',' | b'=' | b'(' | b')' | b'{') {
                    break;
                }
                i += 1;
            }
        }
        out.push(Tok {
            text: text[start..i].to_owned(),
            at: start,
        });
    }
    out
}

/// A value as written: a number, a parameter, `{expr}` or `'expr'`.
pub(crate) fn value(text: &str) -> Result<Expr, String> {
    let t = text.trim();
    let t = t
        .strip_prefix('\'')
        .and_then(|r| r.strip_suffix('\''))
        .unwrap_or(t);
    expr::parse(t)
}

/// The `name=value` assignments of `raw`, each value as written up to
/// the next name. An `=` inside brackets or quotes, or part of `==`,
/// `!=`, `<=` or `>=`, assigns nothing.
fn assignments(raw: &str) -> Result<Vec<(String, String)>, String> {
    let b = raw.as_bytes();
    let mut eqs = Vec::new();
    let mut depth = 0i32;
    let mut quote = None;
    for i in 0..b.len() {
        let c = b[i];
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            b'\'' | b'"' => quote = Some(c),
            b'(' | b'{' => depth += 1,
            b')' | b'}' => depth -= 1,
            b'=' if depth == 0 => {
                let prev = if i > 0 { b[i - 1] } else { b' ' };
                let next = b.get(i + 1).copied().unwrap_or(b' ');
                if !matches!(prev, b'=' | b'!' | b'<' | b'>') && next != b'=' {
                    eqs.push(i);
                }
            }
            _ => {}
        }
    }
    // Each name: the word just before its `=`.
    let mut names = Vec::new();
    for &e in &eqs {
        let before = raw[..e].trim_end();
        let start = before
            .rfind(|c: char| c.is_whitespace() || c == ',')
            .map_or(0, |i| {
                i + before[i..].chars().next().map_or(1, char::len_utf8)
            });
        let name = &before[start..];
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(format!("{} doesn't read", raw.trim()));
        }
        names.push((start, name.to_ascii_lowercase()));
    }
    let lead = &raw[..names.first().map_or(raw.len(), |n| n.0)];
    if !lead.trim().trim_matches(',').trim().is_empty() {
        return Err(format!("{} doesn't read", lead.trim()));
    }
    let mut out = Vec::new();
    for (k, (_, name)) in names.iter().enumerate() {
        let end = names.get(k + 1).map_or(raw.len(), |n| n.0);
        let v = raw[eqs[k] + 1..end].trim().trim_matches(',').trim();
        if v.is_empty() {
            return Err(format!("{name} has no value"));
        }
        out.push((name.clone(), v.to_owned()));
    }
    Ok(out)
}

/// The words after an element's nodes: positional ones, `name=value`
/// pairs (lower-case names) and the flags it knows (lower-case).
/// Parentheses are skipped.
struct Args {
    pos: Vec<Tok>,
    kv: Vec<(String, Tok)>,
    flags: Vec<String>,
}

fn args(toks: &[Tok], flags: &[&str]) -> Result<Args, String> {
    let mut a = Args {
        pos: Vec::new(),
        kv: Vec::new(),
        flags: Vec::new(),
    };
    let mut i = 0;
    while i < toks.len() {
        let t = &toks[i];
        if t.text == "(" || t.text == ")" {
            i += 1;
        } else if toks.get(i + 1).is_some_and(|n| n.text == "=") {
            let v = toks
                .get(i + 2)
                .ok_or_else(|| format!("{} has no value", t.text))?;
            a.kv.push((t.lower(), v.clone()));
            i += 3;
        } else if flags.contains(&t.lower().as_str()) {
            a.flags.push(t.lower());
            i += 1;
        } else if t.text == "=" {
            return Err("'=' without a name".into());
        } else {
            a.pos.push(t.clone());
            i += 1;
        }
    }
    Ok(a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_split_at_spaces_commas_and_signs() {
        let t: Vec<String> = tokens("V1 a 0 pulse(0, 5 {a*(b+1)}) r='x y' \"p q\"")
            .into_iter()
            .map(|t| t.text)
            .collect();
        assert_eq!(
            t,
            [
                "V1",
                "a",
                "0",
                "pulse",
                "(",
                "0",
                "5",
                "{a*(b+1)}",
                ")",
                "r",
                "=",
                "'x y'",
                "\"p q\""
            ]
        );
    }

    #[test]
    fn assignments_take_values_up_to_the_next_name() {
        assert_eq!(
            assignments(" a = 2*b c={min(a, 3)} , d='a == 1' e=1<=2").unwrap(),
            [
                ("a".into(), "2*b".into()),
                ("c".into(), "{min(a, 3)}".into()),
                ("d".into(), "'a == 1'".into()),
                ("e".into(), "1<=2".into()),
            ]
        );
        // A Latin-1 no-break space (0xA0) separates like any space.
        assert_eq!(
            assignments("a=1\u{a0}b=2").unwrap(),
            [("a".into(), "1".into()), ("b".into(), "2".into())]
        );
        assert!(assignments("x a=1").is_err());
        assert!(assignments("a=").is_err());
    }
}
