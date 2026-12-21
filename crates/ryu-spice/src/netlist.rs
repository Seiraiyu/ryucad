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

fn perr(line: usize, message: impl Into<String>) -> Error {
    Error::Parse {
        line,
        message: message.into(),
        file: None,
    }
}

fn unsup(line: usize, what: impl Into<String>) -> Error {
    Error::Unsupported {
        line,
        what: what.into(),
        file: None,
    }
}

/// A value with its line: `Parse` naming `who` when it doesn't read.
fn val(line: usize, who: &str, t: &Tok) -> Result<Expr, Error> {
    value(&t.text).map_err(|m| perr(line, format!("{who}: {m}")))
}

/// The SPICE2 polynomial `p0 + p1·x1 + … + pn·xn + p(n+1)·x1² + p(n+2)·x1·x2 + …`:
/// each degree's monomials in lexicographic order of their
/// non-decreasing variable indices, as many terms as coefficients. A
/// one-variable polynomial with one coefficient is `p1·x1`.
fn polynomial(vars: &[Expr], coefs: Vec<Expr>) -> Expr {
    let mut coefs = coefs;
    if vars.len() == 1 && coefs.len() == 1 {
        coefs.insert(0, Expr::Num(0.0));
    }
    let n = vars.len();
    let mut terms = Vec::new();
    let mut combo: Vec<usize> = Vec::new();
    for c in coefs {
        let mut t = c;
        for &i in &combo {
            t = Expr::Binary(Binary::Mul, Box::new(t), Box::new(vars[i].clone()));
        }
        terms.push(t);
        // The next monomial: the next non-decreasing tuple of this
        // degree, or the first of the next degree.
        let mut k = combo.len();
        loop {
            if k == 0 {
                combo = vec![0; combo.len() + 1];
                break;
            }
            k -= 1;
            if combo[k] + 1 < n {
                let v = combo[k] + 1;
                for slot in &mut combo[k..] {
                    *slot = v;
                }
                break;
            }
        }
    }
    let mut it = terms.into_iter();
    let first = it.next().unwrap_or(Expr::Num(0.0));
    it.fold(first, |a, t| {
        Expr::Binary(Binary::Add, Box::new(a), Box::new(t))
    })
}

/// The keywords of a source line.
const SOURCE_WORDS: [&str; 6] = ["dc", "ac", "pulse", "sin", "exp", "pwl"];

/// Source waveforms the engine doesn't take.
const SOURCE_UNSUPPORTED: [&str; 7] = [
    "sffm", "am", "trnoise", "trrandom", "pat", "distof1", "distof2",
];

/// An independent source's words after its nodes.
fn source(n: usize, who: &str, toks: &[Tok]) -> Result<Source, Error> {
    let mut s = Source::default();
    let is_value = |t: &Tok| {
        let lw = t.lower();
        t.text != "("
            && t.text != ")"
            && !SOURCE_WORDS.contains(&lw.as_str())
            && !SOURCE_UNSUPPORTED.contains(&lw.as_str())
    };
    let mut i = 0;
    while i < toks.len() {
        let t = &toks[i];
        let lw = t.lower();
        i += 1;
        match lw.as_str() {
            "(" | ")" => {}
            "dc" => {
                let v = toks
                    .get(i)
                    .filter(|t| is_value(t))
                    .ok_or_else(|| perr(n, format!("{who}'s dc has no value")))?;
                s.dc = Some(val(n, who, v)?);
                i += 1;
            }
            "ac" => {
                let mut mag = Expr::Num(1.0);
                let mut phase = None;
                if let Some(v) = toks.get(i).filter(|t| is_value(t)) {
                    mag = val(n, who, v)?;
                    i += 1;
                    if let Some(p) = toks.get(i).filter(|t| is_value(t)) {
                        phase = Some(val(n, who, p)?);
                        i += 1;
                    }
                }
                s.ac = Some((mag, phase));
            }
            "pulse" | "sin" | "exp" | "pwl" => {
                let (kind, max) = match lw.as_str() {
                    "pulse" => (WaveKind::Pulse, 7),
                    "sin" => (WaveKind::Sin, 6),
                    "exp" => (WaveKind::Exp, 6),
                    _ => (WaveKind::Pwl, usize::MAX),
                };
                let paren = toks.get(i).is_some_and(|t| t.text == "(");
                if paren {
                    i += 1;
                }
                let mut args = Vec::new();
                while let Some(t) = toks.get(i) {
                    if paren && t.text == ")" {
                        i += 1;
                        break;
                    }
                    if !paren && !is_value(t) {
                        break;
                    }
                    if toks.get(i + 1).is_some_and(|x| x.text == "=") {
                        return Err(unsup(
                            n,
                            format!("{who}'s {} option {}", lw.to_ascii_uppercase(), t.lower()),
                        ));
                    }
                    args.push(val(n, who, t)?);
                    i += 1;
                }
                let ok = match kind {
                    WaveKind::Pwl => !args.is_empty() && args.len() % 2 == 0,
                    _ => !args.is_empty() && args.len() <= max,
                };
                if !ok {
                    return Err(perr(
                        n,
                        format!(
                            "{who}'s {} has {} values",
                            lw.to_ascii_uppercase(),
                            args.len()
                        ),
                    ));
                }
                s.wave = Some(WaveSpec { kind, args });
            }
            w if SOURCE_UNSUPPORTED.contains(&w) => {
                return Err(unsup(n, format!("{who}'s {}", w.to_ascii_uppercase())));
            }
            _ if toks.get(i).is_some_and(|x| x.text == "=") => {
                return Err(unsup(n, format!("{who}'s parameter {lw}")));
            }
            _ if s.dc.is_none() && s.ac.is_none() && s.wave.is_none() => {
                s.dc = Some(val(n, who, t)?);
            }
            _ => return Err(perr(n, format!("{who}: unexpected {}", t.text))),
        }
    }
    Ok(s)
}

/// An element line: its kind by its first letter, its nodes, and its
/// values as written.
fn element(l: &deck::Line, toks: &[Tok], file: Option<&str>) -> Result<Element, Error> {
    let n = l.number;
    let name = toks[0].lower();
    let who = toks[0].text.as_str();
    let letter = name.chars().next().unwrap_or(' ');
    let count = match letter {
        'r' | 'c' | 'l' | 'v' | 'i' | 'e' | 'f' | 'g' | 'h' | 'b' | 'd' | 'w' => 2,
        'q' => 3,
        'm' | 's' | 't' => 4,
        'k' | 'x' => 0,
        _ => {
            return Err(unsup(
                n,
                format!("{who} (a {} element)", letter.to_ascii_uppercase()),
            ));
        }
    };
    let rest = &toks[1..];
    let nodes_toks: Vec<&Tok> = rest
        .iter()
        .filter(|t| t.text != "(" && t.text != ")")
        .take(count)
        .collect();
    if nodes_toks.len() < count || nodes_toks.iter().any(|t| t.text == "=") {
        return Err(perr(
            n,
            format!("{who} has {} nodes, not {count}", nodes_toks.len()),
        ));
    }
    let mut nodes: Vec<String> = nodes_toks.iter().map(|t| t.lower()).collect();
    // The words after the nodes.
    let after = match nodes_toks.last() {
        Some(last) => {
            let i = rest
                .iter()
                .position(|t| std::ptr::eq(t, *last))
                .unwrap_or(0);
            &rest[i + 1..]
        }
        None => rest,
    };
    let bad = |m: String| perr(n, format!("{who}: {m}"));
    let a = |flags: &[&str]| args(after, flags).map_err(bad);
    let only = |a: &Args, keys: &[&str]| -> Result<(), Error> {
        match a.kv.iter().find(|(k, _)| !keys.contains(&k.as_str())) {
            Some((k, _)) => Err(unsup(n, format!("{who}'s parameter {k}"))),
            None => Ok(()),
        }
    };
    let kv = |a: &Args, key: &str| -> Result<Option<Expr>, Error> {
        a.kv.iter()
            .find(|(k, _)| k == key)
            .map(|(_, t)| val(n, who, t))
            .transpose()
    };
    let extra = |a: &Args, max: usize| -> Result<(), Error> {
        match a.pos.get(max) {
            Some(t) => Err(perr(n, format!("{who}: unexpected {}", t.text))),
            None => Ok(()),
        }
    };
    let kind = match letter {
        'r' | 'c' | 'l' => {
            let key = &name[..1];
            let a = a(&[])?;
            let keys: &[&str] = if letter == 'r' { &["r"] } else { &[key, "ic"] };
            only(&a, keys)?;
            extra(&a, 1)?;
            let v = match a.pos.first() {
                Some(t) => val(n, who, t)?,
                None => kv(&a, key)?.ok_or_else(|| perr(n, format!("{who} has no value")))?,
            };
            let ic = kv(&a, "ic")?;
            match letter {
                'r' => ElementKind::R { r: v },
                'c' => ElementKind::C { c: v, ic },
                _ => ElementKind::L { l: v, ic },
            }
        }
        'k' => {
            let a = a(&[])?;
            only(&a, &[])?;
            if a.pos.len() > 3 {
                return Err(unsup(n, format!("{who} coupling more than two inductors")));
            }
            let [l1, l2, k] = a.pos.as_slice() else {
                return Err(perr(n, format!("{who} needs two inductors and a coupling")));
            };
            ElementKind::K {
                l1: l1.lower(),
                l2: l2.lower(),
                k: val(n, who, k)?,
            }
        }
        'v' | 'i' => {
            let s = source(n, who, after)?;
            if letter == 'v' {
                ElementKind::V(s)
            } else {
                ElementKind::I(s)
            }
        }
        'e' | 'g' | 'f' | 'h' => {
            let k = controlled(l, &name, who, after)?;
            if matches!(k, ElementKind::E { .. } | ElementKind::G { .. }) {
                // The linear form's control nodes follow its own.
                nodes.extend(
                    after
                        .iter()
                        .filter(|t| t.text != "(" && t.text != ")")
                        .take(2)
                        .map(Tok::lower),
                );
            }
            k
        }
        'b' => {
            let ok = after.len() >= 3 && after[1].text == "=";
            let voltage = after.first().is_some_and(|t| t.is("v"));
            if !ok || !(voltage || after[0].is("i")) {
                return Err(perr(n, format!("{who} has no v= or i=")));
            }
            let expr = value(&l.text[after[2].at..]).map_err(bad)?;
            ElementKind::B { voltage, expr }
        }
        'd' => {
            let a = a(&["off"])?;
            only(&a, &["area", "ic"])?;
            extra(&a, 2)?;
            let model = a
                .pos
                .first()
                .ok_or_else(|| perr(n, format!("{who} has no model")))?;
            let area = match a.pos.get(1) {
                Some(t) => Some(val(n, who, t)?),
                None => kv(&a, "area")?,
            };
            ElementKind::D {
                model: model.lower(),
                area,
                off: !a.flags.is_empty(),
                ic: kv(&a, "ic")?,
            }
        }
        'q' => {
            let a = a(&["off"])?;
            only(&a, &["area"])?;
            extra(&a, 3)?;
            if a.pos.is_empty() {
                return Err(perr(n, format!("{who} has no model")));
            }
            ElementKind::Q {
                words: a.pos.iter().map(Tok::lower).collect(),
                area: kv(&a, "area")?,
                off: !a.flags.is_empty(),
            }
        }
        'm' => {
            let a = a(&["off"])?;
            only(&a, &["l", "w", "ad", "as", "pd", "ps", "nrd", "nrs", "m"])?;
            extra(&a, 1)?;
            let model = a
                .pos
                .first()
                .ok_or_else(|| perr(n, format!("{who} has no model")))?;
            ElementKind::M {
                model: model.lower(),
                values: MosValues {
                    l: kv(&a, "l")?,
                    w: kv(&a, "w")?,
                    ad: kv(&a, "ad")?,
                    as_: kv(&a, "as")?,
                    pd: kv(&a, "pd")?,
                    ps: kv(&a, "ps")?,
                    nrd: kv(&a, "nrd")?,
                    nrs: kv(&a, "nrs")?,
                    m: kv(&a, "m")?,
                },
                off: !a.flags.is_empty(),
            }
        }
        's' | 'w' => {
            let a = a(&["on", "off"])?;
            only(&a, &[])?;
            let want = if letter == 's' { 1 } else { 2 };
            extra(&a, want)?;
            if a.pos.len() < want {
                return Err(perr(n, format!("{who} has no model")));
            }
            let on = a.flags.last().map(|f| f == "on");
            let model = a.pos[want - 1].lower();
            if letter == 's' {
                ElementKind::S { model, on }
            } else {
                ElementKind::W {
                    vname: a.pos[0].lower(),
                    model,
                    on,
                }
            }
        }
        't' => {
            let a = a(&[])?;
            only(&a, &["z0", "zo", "td", "f", "nl"])?;
            extra(&a, 0)?;
            let z0 = match kv(&a, "z0")? {
                Some(z) => z,
                None => kv(&a, "zo")?.ok_or_else(|| perr(n, format!("{who} has no z0")))?,
            };
            ElementKind::T {
                z0,
                td: kv(&a, "td")?,
                f: kv(&a, "f")?,
                nl: kv(&a, "nl")?,
            }
        }
        _ => {
            // X: ports, the subcircuit, then `params:` or assignments.
            let mut pos = Vec::new();
            let mut tail = None;
            for (i, t) in rest.iter().enumerate() {
                let lw = t.lower();
                if let Some(after) = lw.strip_prefix("params:") {
                    tail = Some(t.at + t.text.len() - after.len());
                    break;
                }
                if rest.get(i + 1).is_some_and(|x| x.text == "=") {
                    tail = Some(t.at);
                    break;
                }
                if t.text != "(" && t.text != ")" {
                    pos.push(lw);
                }
            }
            let subckt = pos
                .pop()
                .ok_or_else(|| perr(n, format!("{who} has no subcircuit")))?;
            let params = match tail {
                Some(at) => assignments(&l.text[at..])
                    .map_err(bad)?
                    .into_iter()
                    .map(|(k, v)| value(&v).map(|e| (k, e)).map_err(bad))
                    .collect::<Result<Vec<_>, _>>()?,
                None => Vec::new(),
            };
            return Ok(Element {
                name,
                line: n,
                file: file.map(str::to_owned),
                nodes: pos,
                kind: ElementKind::X { subckt, params },
            });
        }
    };
    Ok(Element {
        name,
        line: n,
        file: file.map(str::to_owned),
        nodes,
        kind,
    })
}

/// `E`, `G`, `F` and `H` in their linear, `VALUE`, `TABLE` and `POLY`
/// forms.
fn controlled(l: &deck::Line, name: &str, who: &str, after: &[Tok]) -> Result<ElementKind, Error> {
    let n = l.number;
    let bad = |m: String| perr(n, format!("{who}: {m}"));
    let letter = &name[..1];
    let voltage = letter == "e" || letter == "h";
    let by_voltage = letter == "e" || letter == "g";
    let first = after.first().map(Tok::lower).unwrap_or_default();
    match first.as_str() {
        "value" if by_voltage => {
            let raw = l.text[after[0].at + after[0].text.len()..].trim();
            let raw = raw.strip_prefix('=').unwrap_or(raw);
            let expr = value(raw).map_err(bad)?;
            return Ok(ElementKind::B { voltage, expr });
        }
        "table" if by_voltage => {
            let raw = &l.text[after[0].at + after[0].text.len()..];
            let eq = assignment_eq(raw).ok_or_else(|| bad("TABLE without '='".into()))?;
            let x = value(&raw[..eq]).map_err(bad)?;
            let points: String = raw[eq + 1..]
                .chars()
                .map(|c| if matches!(c, '(' | ')' | ',') { ' ' } else { c })
                .collect();
            let mut args = vec![x];
            for p in points.split_whitespace() {
                args.push(value(p).map_err(bad)?);
            }
            if args.len() < 3 || args.len() % 2 == 0 {
                return Err(bad("TABLE needs (x, y) pairs".into()));
            }
            return Ok(ElementKind::B {
                voltage,
                expr: Expr::Call(Func::Table, args),
            });
        }
        "poly" => {
            let words: Vec<&Tok> = after[1..]
                .iter()
                .filter(|t| t.text != "(" && t.text != ")")
                .collect();
            let dim = words
                .first()
                .and_then(|t| t.text.parse::<usize>().ok())
                .filter(|d| *d >= 1)
                .ok_or_else(|| bad("POLY without its dimension".into()))?;
            let per = if by_voltage { 2 } else { 1 };
            let names = words
                .get(1..1 + per * dim)
                .ok_or_else(|| bad("POLY's controls missing".into()))?;
            let vars: Vec<Expr> = if by_voltage {
                names
                    .chunks(2)
                    .map(|p| Expr::V(p[0].lower(), Some(p[1].lower())))
                    .collect()
            } else {
                names.iter().map(|t| Expr::I(t.lower())).collect()
            };
            let coefs = words[1 + per * dim..]
                .iter()
                .map(|t| val(n, who, t))
                .collect::<Result<Vec<_>, _>>()?;
            if coefs.is_empty() {
                return Err(bad("POLY has no coefficients".into()));
            }
            return Ok(ElementKind::B {
                voltage,
                expr: polynomial(&vars, coefs),
            });
        }
        "laplace" | "freq" | "chebyshev" => {
            return Err(unsup(n, format!("{who}'s {}", first.to_ascii_uppercase())));
        }
        _ => {}
    }
    let a = args(after, &[]).map_err(bad)?;
    if let Some((k, _)) = a.kv.first() {
        return Err(unsup(n, format!("{who}'s parameter {k}")));
    }
    let want = if by_voltage { 3 } else { 2 };
    if a.pos.len() != want {
        return Err(perr(
            n,
            format!(
                "{who} needs {} then a gain",
                if by_voltage {
                    "two control nodes"
                } else {
                    "a source"
                }
            ),
        ));
    }
    let gain = val(n, who, &a.pos[want - 1])?;
    Ok(match letter {
        "e" => ElementKind::E { gain },
        "g" => ElementKind::G { gain },
        "f" => ElementKind::F {
            vname: a.pos[0].lower(),
            gain,
        },
        _ => ElementKind::H {
            vname: a.pos[0].lower(),
            gain,
        },
    })
}

/// The first assigning `=` of `raw` outside brackets (not part of a
/// comparison).
fn assignment_eq(raw: &str) -> Option<usize> {
    let b = raw.as_bytes();
    let mut depth = 0i32;
    for i in 0..b.len() {
        match b[i] {
            b'(' | b'{' => depth += 1,
            b')' | b'}' => depth -= 1,
            b'=' if depth == 0 => {
                let prev = if i > 0 { b[i - 1] } else { b' ' };
                let next = b.get(i + 1).copied().unwrap_or(b' ');
                if !matches!(prev, b'=' | b'!' | b'<' | b'>') && next != b'=' {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// `e` as it reads from inside `file`: the file named in its text, and
/// in its `file` when no inner include named one first (so `file` is
/// the innermost, the one `line` is in).
pub(crate) fn in_file(e: Error, file: Option<&str>) -> Error {
    let Some(f) = file else { return e };
    let inner = |given: Option<String>| given.or_else(|| Some(f.to_owned()));
    match e {
        Error::Parse {
            line,
            message,
            file,
        } => Error::Parse {
            line,
            message: format!("{f}: {message}"),
            file: inner(file),
        },
        Error::Unsupported { line, what, file } => Error::Unsupported {
            line,
            what: format!("{f}: {what}"),
            file: inner(file),
        },
        Error::Undefined {
            line,
            what,
            name,
            file,
        } => Error::Undefined {
            line,
            what,
            name: format!("{name} (in {f})"),
            file: inner(file),
        },
        Error::Encrypted { line, file } => Error::Encrypted {
            line,
            file: inner(file),
        },
        other => other,
    }
}

/// How deep includes may nest, so a file including itself is refused.
const MAX_INCLUDE_DEPTH: usize = 16;

/// `s` without one pair of surrounding double or single quotes.
fn unquote(s: &str) -> &str {
    let s = s.trim();
    for q in ['"', '\''] {
        if let Some(inner) = s.strip_prefix(q).and_then(|r| r.strip_suffix(q)) {
            return inner;
        }
    }
    s
}

/// The definitions being read: the top level, or a `.subckt` open
/// (`head`, its body empty until its `.ends`).
#[derive(Default)]
struct Frame {
    head: Option<Subckt>,
    elements: Vec<Element>,
    models: Vec<Model>,
    subckts: Vec<Subckt>,
    params: Vec<Param>,
}

struct Reader<'o> {
    opts: &'o ParseOptions<'o>,
    frames: Vec<Frame>,
    c: Circuit,
    depth: usize,
}

const OUTPUT: [&str; 10] = [
    ".print",
    ".plot",
    ".probe",
    ".save",
    ".meas",
    ".measure",
    ".four",
    ".width",
    ".title",
    ".backanno",
];

/// Reads SPICE text. See the module's notes for what it takes and how
/// it refuses.
pub fn parse(bytes: &[u8], opts: &ParseOptions) -> Result<Circuit, Error> {
    let mut r = Reader {
        opts,
        frames: vec![Frame::default()],
        c: Circuit::default(),
        depth: 0,
    };
    if opts.title {
        let text = deck::latin1(bytes);
        let first = text.split('\n').next().unwrap_or("");
        r.c.title = first.strip_suffix('\r').unwrap_or(first).trim().to_owned();
    }
    r.read(bytes, None, None, opts.title, opts.title)?;
    let top = r.frames.pop().unwrap_or_default();
    r.c.elements = top.elements;
    r.c.models = top.models;
    r.c.subckts = top.subckts;
    r.c.params = top.params;
    Ok(r.c)
}

impl Reader<'_> {
    /// Reads `bytes` (from `file`, `None` for the text itself), only
    /// library section `want` when given. `title` skips the first line;
    /// `commands` allows analyses, options and `.temp`.
    fn read(
        &mut self,
        bytes: &[u8],
        file: Option<&str>,
        want: Option<&str>,
        title: bool,
        commands: bool,
    ) -> Result<(), Error> {
        self.read_inner(bytes, file, want, title, commands)
            .map_err(|e| in_file(e, file))
    }

    fn read_inner(
        &mut self,
        bytes: &[u8],
        file: Option<&str>,
        want: Option<&str>,
        title: bool,
        commands: bool,
    ) -> Result<(), Error> {
        if let Some(line) = deck::read(bytes).encrypted {
            return Err(Error::Encrypted { line, file: None });
        }
        let open = self.frames.len();
        let mut section: Option<String> = None;
        let mut found = want.is_none();
        let mut control: Option<usize> = None;
        for l in deck::lines(bytes) {
            if title && l.number == 1 {
                continue;
            }
            let toks = tokens(&l.text);
            let Some(head) = toks.first() else { continue };
            let head = head.lower();
            if control.is_some() {
                if head == ".endc" {
                    control = None;
                }
                continue;
            }
            match head.as_str() {
                ".lib" if toks.len() == 2 => {
                    if section.is_some() {
                        return Err(perr(l.number, ".lib section inside another"));
                    }
                    let name = toks[1].lower();
                    found |= want.is_some_and(|w| w.eq_ignore_ascii_case(&name));
                    section = Some(name);
                    continue;
                }
                ".endl" => {
                    if section.take().is_none() {
                        return Err(perr(l.number, ".endl without a .lib section"));
                    }
                    continue;
                }
                _ => {}
            }
            let reading = match (want, &section) {
                (None, None) => true,
                (Some(w), Some(s)) => w.eq_ignore_ascii_case(s),
                _ => false,
            };
            if !reading {
                continue;
            }
            if head == ".end" {
                break;
            }
            if head == ".control" {
                self.c
                    .warnings
                    .push(in_file(unsup(l.number, ".control"), file));
                control = Some(l.number);
                continue;
            }
            if head.starts_with('.') {
                self.command(&l, &toks, &head, file, commands)?;
            } else {
                let e = element(&l, &toks, file)?;
                self.frame().elements.push(e);
            }
        }
        if let Some(w) = want
            && !found
        {
            return Err(Error::Undefined {
                line: 1,
                what: "lib section",
                name: w.to_ascii_lowercase(),
                file: None,
            });
        }
        if self.frames.len() > open {
            let line = self.frames[open].head.as_ref().map_or(1, |h| h.line);
            return Err(perr(line, ".subckt without its .ends"));
        }
        Ok(())
    }

    fn frame(&mut self) -> &mut Frame {
        self.frames
            .last_mut()
            .expect("the top frame is never closed")
    }

    fn include(
        &mut self,
        line: usize,
        path: &str,
        section: Option<&str>,
        commands: bool,
    ) -> Result<(), Error> {
        if self.depth >= MAX_INCLUDE_DEPTH {
            return Err(perr(
                line,
                format!("includes nested more than {MAX_INCLUDE_DEPTH} deep at {path}"),
            ));
        }
        let bytes = (self.opts.include)(path, section).ok_or_else(|| Error::Undefined {
            line,
            what: "file",
            name: path.to_owned(),
            file: None,
        })?;
        self.depth += 1;
        let r = self.read(&bytes, Some(path), section, false, commands);
        self.depth -= 1;
        r
    }

    fn command(
        &mut self,
        l: &deck::Line,
        toks: &[Tok],
        head: &str,
        file: Option<&str>,
        commands: bool,
    ) -> Result<(), Error> {
        let n = l.number;
        let rest = l.text[toks[0].at + toks[0].text.len()..].trim();
        let inside = self.frames.len() > 1;
        let place = if inside {
            "a subcircuit"
        } else {
            "a model file"
        };
        match head {
            ".model" => {
                let m = model(n, toks, file)?;
                self.frame().models.push(m);
            }
            ".subckt" => {
                let name = toks
                    .get(1)
                    .ok_or_else(|| perr(n, ".subckt without a name"))?
                    .lower();
                let mut ports = Vec::new();
                let mut tail = None;
                for (i, t) in toks.iter().enumerate().skip(2) {
                    let lw = t.lower();
                    if lw.starts_with("optional:") {
                        return Err(unsup(n, ".subckt with optional: nodes"));
                    }
                    if let Some(after) = lw.strip_prefix("params:") {
                        tail = Some(t.at + t.text.len() - after.len());
                        break;
                    }
                    if toks.get(i + 1).is_some_and(|x| x.text == "=") {
                        tail = Some(t.at);
                        break;
                    }
                    ports.push(lw);
                }
                let defaults = match tail {
                    Some(at) => assignments(&l.text[at..])
                        .map_err(|m| perr(n, format!(".subckt {name}: {m}")))?
                        .into_iter()
                        .map(|(k, v)| {
                            value(&v)
                                .map(|e| (k.clone(), e))
                                .map_err(|m| perr(n, format!(".subckt {name}'s {k}: {m}")))
                        })
                        .collect::<Result<Vec<_>, _>>()?,
                    None => Vec::new(),
                };
                self.frames.push(Frame {
                    head: Some(Subckt {
                        name,
                        ports,
                        defaults,
                        elements: Vec::new(),
                        models: Vec::new(),
                        subckts: Vec::new(),
                        params: Vec::new(),
                        line: n,
                        file: file.map(str::to_owned),
                    }),
                    ..Frame::default()
                });
            }
            ".ends" => {
                if !inside {
                    return Err(perr(n, ".ends without a .subckt"));
                }
                let f = self.frames.pop().expect("inside a subcircuit");
                let head = f.head.expect("a subcircuit's head");
                self.frame().subckts.push(Subckt {
                    elements: f.elements,
                    models: f.models,
                    subckts: f.subckts,
                    params: f.params,
                    ..head
                });
            }
            ".param" => {
                for (k, v) in assignments(rest).map_err(|m| perr(n, format!(".param: {m}")))? {
                    let value = value(&v).map_err(|m| perr(n, format!(".param {k}: {m}")))?;
                    self.frame().params.push(Param {
                        name: k,
                        value,
                        line: n,
                        file: file.map(str::to_owned),
                    });
                }
            }
            ".include" | ".inc" | ".incl" => {
                if rest.is_empty() {
                    return Err(perr(n, ".include without a file"));
                }
                self.include(n, unquote(rest), None, commands)?;
            }
            ".lib" => {
                // `.lib file section`; a lone `.lib section` opens a block.
                let (Some(f), Some(s)) = (toks.get(1), toks.get(2)) else {
                    return Err(perr(n, ".lib without a file or a section"));
                };
                self.include(n, unquote(&f.text), Some(&s.text), commands)?;
            }
            ".op" | ".dc" | ".ac" | ".tran" | ".options" | ".option" | ".opt" | ".temp" => {
                if inside || !commands {
                    let what = if head.starts_with(".opt") || head == ".temp" {
                        format!("{head} in {place}")
                    } else {
                        format!("an analysis in {place}")
                    };
                    return Err(unsup(n, what));
                }
                match head {
                    ".op" => self.c.analyses.push((Analysis::Op, n)),
                    ".dc" => self.c.analyses.push((Analysis::Dc(dc(n, &toks[1..])?), n)),
                    ".ac" => self.c.analyses.push((Analysis::Ac(ac(n, &toks[1..])?), n)),
                    ".tran" => self
                        .c
                        .analyses
                        .push((Analysis::Tran(tran(n, &toks[1..])?), n)),
                    ".temp" => {
                        let t = toks
                            .get(1)
                            .ok_or_else(|| perr(n, ".temp without a value"))?;
                        self.c.temp.get_or_insert(constant(n, ".temp", t)?);
                    }
                    _ => self.options(n, head, &toks[1..])?,
                }
            }
            _ if OUTPUT.contains(&head) => self.c.warnings.push(in_file(unsup(n, head), file)),
            _ => return Err(unsup(n, head)),
        }
        Ok(())
    }

    /// `.options` in the order written.
    fn options(&mut self, n: usize, head: &str, toks: &[Tok]) -> Result<(), Error> {
        let mut i = 0;
        while i < toks.len() {
            let t = &toks[i];
            if toks.get(i + 1).is_some_and(|x| x.text == "=") {
                let v = toks
                    .get(i + 2)
                    .ok_or_else(|| perr(n, format!("{head}: {} has no value", t.text)))?;
                let option = match crate::num::number(&v.text) {
                    Some(x) => (t.lower(), x),
                    None => (format!("{}={}", t.lower(), v.lower()), 1.0),
                };
                self.c.options.push(option);
                i += 3;
            } else if t.text == "=" {
                return Err(perr(n, format!("{head}: '=' without a name")));
            } else {
                self.c.options.push((t.lower(), 1.0));
                i += 1;
            }
        }
        Ok(())
    }
}

/// A constant: a value with no parameter.
fn constant(n: usize, what: &str, t: &Tok) -> Result<f64, Error> {
    let e = val(n, what, t)?;
    if !e.params().is_empty() {
        return Err(unsup(n, format!("a parameter in {what}'s values")));
    }
    e.eval(&|_| None)
        .map_err(|m| perr(n, format!("{what}: {m}")))
}

fn model(n: usize, toks: &[Tok], file: Option<&str>) -> Result<Model, Error> {
    let (Some(name), Some(kind)) = (toks.get(1), toks.get(2)) else {
        return Err(perr(n, ".model without a name and a type"));
    };
    let kind = kind.lower();
    if kind.starts_with("ako") {
        return Err(unsup(n, ".model ako:"));
    }
    let who = format!(".model {}", name.text);
    let a = args(&toks[3..], &[]).map_err(|m| perr(n, format!("{who}: {m}")))?;
    if let Some(t) = a.pos.first() {
        return Err(perr(n, format!("{who}: {} doesn't read", t.text)));
    }
    let params =
        a.kv.iter()
            .map(|(k, t)| val(n, &who, t).map(|e| (k.clone(), e)))
            .collect::<Result<Vec<_>, _>>()?;
    Ok(Model {
        name: name.lower(),
        kind,
        params,
        line: n,
        file: file.map(str::to_owned),
    })
}

/// `.dc [lin] [param] name start stop step [[param] name2 start2 stop2 step2]`:
/// the first sweep inner, the second outer.
fn dc(n: usize, toks: &[Tok]) -> Result<DcSweep, Error> {
    let mut words: Vec<&Tok> = toks.iter().collect();
    if words.first().is_some_and(|t| t.is("lin")) {
        words.remove(0);
    }
    if let Some(t) = words
        .first()
        .filter(|t| t.is("dec") || t.is("oct") || t.is("list"))
    {
        return Err(unsup(n, format!(".dc {}", t.lower())));
    }
    let mut sweeps = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let param = words[i].is("param");
        if param {
            i += 1;
        }
        let Some(g) = words.get(i..i + 4) else {
            return Err(perr(n, ".dc needs a name, a start, a stop and a step"));
        };
        let what = g[0].lower();
        if what == "temp" && !param {
            return Err(unsup(n, ".dc temp"));
        }
        let step = constant(n, ".dc", g[3])?;
        if step == 0.0 {
            return Err(perr(n, ".dc's step is 0"));
        }
        let param = param || !(what.starts_with('v') || what.starts_with('i'));
        sweeps.push(DcSweep {
            what,
            param,
            start: constant(n, ".dc", g[1])?,
            stop: constant(n, ".dc", g[2])?,
            step,
            outer: None,
        });
        i += 4;
    }
    if sweeps.len() > 2 || sweeps.is_empty() {
        return Err(perr(n, ".dc takes one or two sweeps"));
    }
    let mut inner = sweeps.remove(0);
    inner.outer = sweeps.pop().map(Box::new);
    Ok(inner)
}

fn ac(n: usize, toks: &[Tok]) -> Result<AcSweep, Error> {
    let [scale, points, start, stop] = toks else {
        return Err(perr(
            n,
            ".ac needs dec, oct or lin, a count, a start and a stop",
        ));
    };
    let scale = match scale.lower().as_str() {
        "dec" => AcScale::Dec,
        "oct" => AcScale::Oct,
        "lin" => AcScale::Lin,
        other => {
            return Err(perr(
                n,
                format!(".ac's scale {other} isn't dec, oct or lin"),
            ));
        }
    };
    let p = constant(n, ".ac", points)?;
    if !(p >= 1.0 && p.fract() == 0.0 && p < 1e15) {
        return Err(perr(
            n,
            format!(".ac's count {p} isn't a whole number from 1"),
        ));
    }
    Ok(AcSweep {
        scale,
        points: p as u64,
        start: constant(n, ".ac", start)?,
        stop: constant(n, ".ac", stop)?,
    })
}

fn tran(n: usize, toks: &[Tok]) -> Result<TranSpec, Error> {
    let uic = toks.last().is_some_and(|t| t.is("uic"));
    let vals = &toks[..toks.len() - usize::from(uic)];
    if !(2..=4).contains(&vals.len()) {
        return Err(perr(
            n,
            ".tran needs a step and a stop, then a start and a largest step",
        ));
    }
    let v = vals
        .iter()
        .map(|t| constant(n, ".tran", t))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(TranSpec {
        step: v[0],
        stop: v[1],
        start: v.get(2).copied().unwrap_or(0.0),
        max_step: v.get(3).copied(),
        uic,
    })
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

    fn num(v: f64) -> Expr {
        Expr::Num(v)
    }

    #[test]
    fn the_polynomial_runs_through_every_degree() {
        let v = [Expr::Param("a".into()), Expr::Param("b".into())];
        let p = polynomial(&v, (0..10).map(|i| num(f64::from(i))).collect());
        let x = p
            .eval(&|n| if n == "a" { Some(2.0) } else { Some(3.0) })
            .unwrap();
        // 0 + 1a + 2b + 3a² + 4ab + 5b² + 6a³ + 7a²b + 8ab² + 9b³ at a=2, b=3.
        assert_eq!(
            x,
            2.0 + 6.0 + 12.0 + 24.0 + 45.0 + 48.0 + 84.0 + 144.0 + 243.0
        );
    }

    fn src(text: &str) -> Result<Source, Error> {
        source(1, "V1", &tokens(text))
    }

    #[test]
    fn a_source_reads_its_values_and_waves() {
        assert_eq!(src("5").unwrap().dc, Some(num(5.0)));
        let s = src("DC 1 AC 2 45 SIN(0 1 1k)").unwrap();
        assert_eq!(s.dc, Some(num(1.0)));
        assert_eq!(s.ac, Some((num(2.0), Some(num(45.0)))));
        assert_eq!(
            s.wave,
            Some(WaveSpec {
                kind: WaveKind::Sin,
                args: vec![num(0.0), num(1.0), num(1e3)]
            })
        );
        let s = src("pulse 0 5 {td} ac").unwrap();
        assert_eq!(s.wave.unwrap().args[2], Expr::Param("td".into()));
        assert_eq!(s.ac, Some((num(1.0), None)));
        assert_eq!(src("pwl(0 0 1 1 2)"), Err(perr(1, "V1's PWL has 5 values")));
        assert_eq!(src("pwl(0 0 1 1 r=0)"), Err(unsup(1, "V1's PWL option r")));
        assert_eq!(src("dc"), Err(perr(1, "V1's dc has no value")));
        assert_eq!(src("am(1 2 3)"), Err(unsup(1, "V1's AM")));
        assert_eq!(src("1 2"), Err(perr(1, "V1: unexpected 2")));
    }

    /// The element lines of `text` after its first (a title), each read
    /// on its own.
    fn elements(text: &str) -> Result<Vec<Element>, Error> {
        deck::lines(text.as_bytes())
            .into_iter()
            .filter(|l| l.number > 1)
            .map(|l| element(&l, &tokens(&l.text), None))
            .collect()
    }

    #[test]
    fn passives_read_with_their_values() {
        let c = elements("t\nR1 A B 10k\nr2 b 0 r={rv}\nC1 b 0 1u ic=2\nL1 b c 1m\nK1 L1 L2 0.9\n")
            .unwrap();
        let e = &c;
        assert_eq!((e[0].name.as_str(), e[0].line), ("r1", 2));
        assert_eq!(e[0].nodes, ["a", "b"]);
        assert_eq!(e[0].kind, ElementKind::R { r: num(10e3) });
        assert_eq!(
            e[1].kind,
            ElementKind::R {
                r: Expr::Param("rv".into())
            }
        );
        assert_eq!(
            e[2].kind,
            ElementKind::C {
                c: num(1e-6),
                ic: Some(num(2.0))
            }
        );
        assert_eq!(
            e[3].kind,
            ElementKind::L {
                l: num(1e-3),
                ic: None
            }
        );
        assert_eq!(
            e[4].kind,
            ElementKind::K {
                l1: "l1".into(),
                l2: "l2".into(),
                k: num(0.9)
            }
        );
        assert_eq!(e[4].nodes, [] as [String; 0]);
    }

    #[test]
    fn sources_read_dc_ac_and_waves() {
        let c = elements(
            "t\nV1 1 0 5\nV2 2 0 DC 1 AC 2 45\nV3 3 0 PULSE(0 5 1n 1n 1n 10n 20n)\n\
             I1 0 4 sin 0, 1, 1k\nV4 5 0 pwl(0 0 1u 5) ac\nV5 6 0\n",
        )
        .unwrap();
        let src = |i: usize| match &c[i].kind {
            ElementKind::V(s) | ElementKind::I(s) => s.clone(),
            k => panic!("{k:?}"),
        };
        assert_eq!(src(0).dc, Some(num(5.0)));
        assert_eq!(src(1).dc, Some(num(1.0)));
        assert_eq!(src(1).ac, Some((num(2.0), Some(num(45.0)))));
        let p = src(2).wave.unwrap();
        assert_eq!((p.kind, p.args.len()), (WaveKind::Pulse, 7));
        assert_eq!(p.args[6], num(20e-9));
        let s = src(3).wave.unwrap();
        assert_eq!(
            (s.kind, s.args),
            (WaveKind::Sin, vec![num(0.0), num(1.0), num(1e3)])
        );
        assert!(matches!(c[3].kind, ElementKind::I(_)));
        let w = src(4);
        assert_eq!(w.wave.unwrap().kind, WaveKind::Pwl);
        assert_eq!(w.ac, Some((num(1.0), None)));
        assert_eq!(src(5), Source::default());
    }

    #[test]
    fn controlled_sources_read_linear_and_as_behavioural() {
        let c = elements(
            "t\nE1 o 0 a b 10\nG1 o 0 a 0 1m\nF1 o 0 vs 2\nH1 o 0 vs 3\n\
             E2 o 0 VALUE = {V(a)*2}\nG2 o 0 value={I(vs)}\n\
             E3 o 0 TABLE {V(a)} = (0,0) (1, 5)\n\
             E4 o 0 POLY(2) a 0 b 0 1 2 3 4 5 6\nF2 o 0 poly(1) vs 7\nB1 o 0 i=V(a)^2\n",
        )
        .unwrap();
        let k = |i: usize| c[i].kind.clone();
        assert_eq!(c[0].nodes, ["o", "0", "a", "b"]);
        assert_eq!(k(0), ElementKind::E { gain: num(10.0) });
        assert_eq!(k(1), ElementKind::G { gain: num(1e-3) });
        assert_eq!(
            k(2),
            ElementKind::F {
                vname: "vs".into(),
                gain: num(2.0)
            }
        );
        assert_eq!(
            k(3),
            ElementKind::H {
                vname: "vs".into(),
                gain: num(3.0)
            }
        );
        assert_eq!(
            k(4),
            ElementKind::B {
                voltage: true,
                expr: expr::parse("V(a)*2").unwrap()
            }
        );
        assert_eq!(
            k(5),
            ElementKind::B {
                voltage: false,
                expr: Expr::I("vs".into())
            }
        );
        assert_eq!(
            k(6),
            ElementKind::B {
                voltage: true,
                expr: expr::parse("table(V(a), 0, 0, 1, 5)").unwrap()
            }
        );
        // SPICE2's order: p0 + p1·xa + p2·xb + p3·xa² + p4·xa·xb + p5·xb².
        assert_eq!(
            k(7),
            ElementKind::B {
                voltage: true,
                expr: expr::parse(
                    "1 + 2*V(a,0) + 3*V(b,0) + 4*V(a,0)*V(a,0) + 5*V(a,0)*V(b,0) + 6*V(b,0)*V(b,0)"
                )
                .unwrap()
            }
        );
        // One coefficient on a one-variable POLY is the linear one.
        assert_eq!(
            k(8),
            ElementKind::B {
                voltage: false,
                expr: expr::parse("0 + 7*I(vs)").unwrap()
            }
        );
        assert_eq!(
            k(9),
            ElementKind::B {
                voltage: false,
                expr: expr::parse("V(a)^2").unwrap()
            }
        );
    }

    #[test]
    fn semiconductors_switches_and_lines_read() {
        let c = elements(
            "t\nD1 a k dmod 2 off ic=0.3\nQ1 c b e qmod\nQ2 c b e s qmod 3 off\n\
             M1 d g s b nch l=1u w={wd} m=2\nS1 1 2 3 4 smod on\nW1 1 2 vs wmod\n\
             T1 1 0 2 0 z0=50 td=1n\nT2 1 0 2 0 zo=75 f=1meg nl=0.5\n",
        )
        .unwrap();
        let k = |i: usize| c[i].kind.clone();
        assert_eq!(
            k(0),
            ElementKind::D {
                model: "dmod".into(),
                area: Some(num(2.0)),
                off: true,
                ic: Some(num(0.3))
            }
        );
        assert_eq!(
            k(1),
            ElementKind::Q {
                words: vec!["qmod".into()],
                area: None,
                off: false
            }
        );
        assert_eq!(
            k(2),
            ElementKind::Q {
                words: vec!["s".into(), "qmod".into(), "3".into()],
                area: None,
                off: true
            }
        );
        let ElementKind::M { model, values, off } = k(3) else {
            panic!()
        };
        assert_eq!((model.as_str(), off), ("nch", false));
        assert_eq!(values.l, Some(num(1e-6)));
        assert_eq!(values.w, Some(Expr::Param("wd".into())));
        assert_eq!(values.m, Some(num(2.0)));
        assert_eq!(
            k(4),
            ElementKind::S {
                model: "smod".into(),
                on: Some(true)
            }
        );
        assert_eq!(
            k(5),
            ElementKind::W {
                vname: "vs".into(),
                model: "wmod".into(),
                on: None
            }
        );
        assert_eq!(
            k(6),
            ElementKind::T {
                z0: num(50.0),
                td: Some(num(1e-9)),
                f: None,
                nl: None
            }
        );
        assert_eq!(
            k(7),
            ElementKind::T {
                z0: num(75.0),
                td: None,
                f: Some(num(1e6)),
                nl: Some(num(0.5))
            }
        );
    }

    #[test]
    fn elements_the_engine_doesnt_take_are_unsupported() {
        for (text, what) in [
            ("J1 d g s jmod", "J1 (a J element)"),
            ("Z1 d g s zmod", "Z1 (a Z element)"),
            ("A1 1 2 amod", "A1 (a A element)"),
            ("U1 1 2 3 x", "U1 (a U element)"),
            ("E1 o 0 LAPLACE {V(a)} = {1/s}", "E1's LAPLACE"),
            ("G1 o 0 FREQ {V(a)} = (0, 0, 0)", "G1's FREQ"),
            ("R1 1 2 1k tc1=0.01", "R1's parameter tc1"),
            ("V1 1 0 sffm(0 1 1k)", "V1's SFFM"),
            ("K1 L1 L2 L3 0.5", "K1 coupling more than two inductors"),
        ] {
            let e = elements(&format!("t\n{text}\n")).unwrap_err();
            assert_eq!(
                e,
                Error::Unsupported {
                    line: 2,
                    what: what.into(),
                    file: None
                },
                "{text}"
            );
        }
    }

    #[test]
    fn element_lines_that_dont_read_are_parse_errors() {
        for (text, message) in [
            ("R1 1 2", "R1 has no value"),
            ("R1 1", "R1 has 1 nodes, not 2"),
            ("R1 1 2 {(1+2}", "R1: unbalanced parentheses"),
            ("B1 1 0 1", "B1 has no v= or i="),
            ("D1 1 0", "D1 has no model"),
            ("E1 1 0 a", "E1 needs two control nodes then a gain"),
            ("E1 1 0 POLY(2) a 0 b 0", "E1: POLY has no coefficients"),
            ("V1 1 0 pulse(0 1 2 3 4 5 6 7)", "V1's PULSE has 8 values"),
            ("V1 1 0 pwl(0 1 2)", "V1's PWL has 3 values"),
            ("V1 1 0 1 2", "V1: unexpected 2"),
        ] {
            let e = elements(&format!("t\n{text}\n")).unwrap_err();
            assert_eq!(
                e,
                Error::Parse {
                    line: 2,
                    message: message.into(),
                    file: None
                },
                "{text}"
            );
        }
    }

    fn no_files(_: &str, _: Option<&str>) -> Option<Vec<u8>> {
        None
    }

    fn read(text: &str) -> Result<Circuit, Error> {
        parse(
            text.as_bytes(),
            &ParseOptions {
                title: true,
                include: &no_files,
            },
        )
    }

    #[test]
    fn subcircuits_models_and_params_keep_their_shape() {
        let c = read(
            "t\n.param vcc=5 r = {vcc*2}\n.model DX D(IS=1e-14, N=1.5)\n\
             .SUBCKT Amp in out PARAMS: gain=10 rl={gain*1k}\n.model dx d is=2e-14\n\
             .param inner=3\n.subckt deep a\nR1 a 0 1\n.ends deep\nE1 out 0 in 0 {gain}\n.ENDS Amp\n\
             X1 1 2 amp params: gain=20\nX2 1 2 AMP gain={vcc}\nX3 1 2 amp\n",
        )
        .unwrap();
        assert_eq!(c.params.len(), 2);
        assert_eq!((c.params[1].name.as_str(), c.params[1].line), ("r", 2));
        assert_eq!(c.models[0].name, "dx");
        assert_eq!(
            c.models[0].params,
            [("is".into(), num(1e-14)), ("n".into(), num(1.5))]
        );
        let s = &c.subckts[0];
        assert_eq!((s.name.as_str(), s.line), ("amp", 4));
        assert_eq!(s.ports, ["in", "out"]);
        assert_eq!(s.defaults[1].0, "rl");
        assert_eq!(s.models[0].params[0].1, num(2e-14));
        assert_eq!(s.params[0].name, "inner");
        assert_eq!(s.subckts[0].name, "deep");
        assert_eq!(s.elements.len(), 1);
        assert_eq!(c.elements.len(), 3);
        assert_eq!(
            c.elements[0].kind,
            ElementKind::X {
                subckt: "amp".into(),
                params: vec![("gain".into(), num(20.0))]
            }
        );
        assert_eq!(c.elements[0].nodes, ["1", "2"]);
        assert_eq!(
            c.elements[1].kind,
            ElementKind::X {
                subckt: "amp".into(),
                params: vec![("gain".into(), Expr::Param("vcc".into()))]
            }
        );
    }

    #[test]
    fn analyses_options_and_temp() {
        let c = read(
            "t\n.op\n.dc V1 0 5 0.1 v2 0 1 0.5\n.dc param rv 1k 2k 100\n.ac dec 10 1 1meg\n\
             .tran 1n 1u 0 2n uic\n.tran 1n 1u\n.options reltol=1e-4 gmin=1e-12 noacct method=gear\n\
             .temp 50\n.print tran v(1)\n.control\nrun\n.endc\n.end\nR1 x y z\n",
        )
        .unwrap();
        assert_eq!(c.title, "t");
        let a: Vec<&Analysis> = c.analyses.iter().map(|(a, _)| a).collect();
        assert_eq!(a[0], &Analysis::Op);
        let Analysis::Dc(d) = a[1] else { panic!() };
        assert_eq!(
            (d.what.as_str(), d.param, d.start, d.stop, d.step),
            ("v1", false, 0.0, 5.0, 0.1)
        );
        let o = d.outer.as_ref().unwrap();
        assert_eq!((o.what.as_str(), o.step), ("v2", 0.5));
        let Analysis::Dc(p) = a[2] else { panic!() };
        assert_eq!((p.what.as_str(), p.param, p.start), ("rv", true, 1e3));
        assert_eq!(
            a[3],
            &Analysis::Ac(AcSweep {
                scale: AcScale::Dec,
                points: 10,
                start: 1.0,
                stop: 1e6
            })
        );
        assert_eq!(
            a[4],
            &Analysis::Tran(TranSpec {
                step: 1e-9,
                stop: 1e-6,
                start: 0.0,
                max_step: Some(2e-9),
                uic: true
            })
        );
        assert_eq!(
            a[5],
            &Analysis::Tran(TranSpec {
                step: 1e-9,
                stop: 1e-6,
                start: 0.0,
                max_step: None,
                uic: false
            })
        );
        assert_eq!(c.analyses[1].1, 3);
        assert_eq!(
            c.options,
            [
                ("reltol".into(), 1e-4),
                ("gmin".into(), 1e-12),
                ("noacct".into(), 1.0),
                ("method=gear".into(), 1.0)
            ]
        );
        assert_eq!(c.temp, Some(50.0));
        let w: Vec<(Option<usize>, String)> = c
            .warnings
            .iter()
            .map(|w| (w.line(), w.to_string()))
            .collect();
        assert_eq!(w[0].0, Some(10));
        assert_eq!(w[1].0, Some(11));
        assert_eq!(w.len(), 2);
        // `.end` stops: the bad line after it is never read.
        assert!(c.elements.is_empty());
    }

    fn files(path: &str, _: Option<&str>) -> Option<Vec<u8>> {
        match path {
            "models.lib" => Some(
                b"* models\n.model d1 d is=1n\n.lib TT\n.model q1 npn bf=100\n.endl\n\
                  .lib FF\n.model q1 npn bf=200\n.include extra.lib\n.endl\n"
                    .to_vec(),
            ),
            "extra.lib" => Some(b".model dx d\n".to_vec()),
            "bad.lib" => Some(b"* bad\n\nR1 1 2\n".to_vec()),
            "nested.lib" => Some(b".include bad.lib\n".to_vec()),
            "an.lib" => Some(b".tran 1 2\n".to_vec()),
            "loop.lib" => Some(b".include loop.lib\n".to_vec()),
            "enc.lib" => Some(b"* x\n$CDNENCSTART\nabc\n$CDNENCFINISH\n".to_vec()),
            _ => None,
        }
    }

    fn read_with_files(text: &str, title: bool) -> Result<Circuit, Error> {
        parse(
            text.as_bytes(),
            &ParseOptions {
                title,
                include: &files,
            },
        )
    }

    #[test]
    fn includes_and_sections_read_what_they_name() {
        let c = read_with_files(
            "t\n.include models.lib\n.lib models.lib FF\nR1 1 0 1\n",
            true,
        )
        .unwrap();
        let m: Vec<(&str, Option<&str>)> = c
            .models
            .iter()
            .map(|m| (m.name.as_str(), m.file.as_deref()))
            .collect();
        // The plain include skips every section; FF's section and its
        // include come with `.lib`.
        assert_eq!(
            m,
            [
                ("d1", Some("models.lib")),
                ("q1", Some("models.lib")),
                ("dx", Some("extra.lib"))
            ]
        );
        assert_eq!(c.models[1].params[0].1, num(200.0));
        assert_eq!(c.models[1].line, 7);
    }

    #[test]
    fn refusals_name_their_line_and_file() {
        let err = |t: &str| read_with_files(t, true).unwrap_err();
        assert_eq!(
            err("t\n\n.include nope.lib\n"),
            Error::Undefined {
                line: 3,
                what: "file",
                name: "nope.lib".into(),
                file: None
            }
        );
        assert_eq!(
            err("t\n.lib models.lib SS\n"),
            Error::Undefined {
                line: 1,
                what: "lib section",
                name: "ss (in models.lib)".into(),
                file: Some("models.lib".into())
            }
        );
        assert_eq!(
            err("t\n.include bad.lib\n"),
            Error::Parse {
                line: 3,
                message: "bad.lib: R1 has no value".into(),
                file: Some("bad.lib".into())
            }
        );
        assert_eq!(
            err("t\n.include nested.lib\n"),
            Error::Parse {
                line: 3,
                message: "nested.lib: bad.lib: R1 has no value".into(),
                file: Some("bad.lib".into())
            }
        );
        assert_eq!(
            err("t\n.include enc.lib\n"),
            Error::Encrypted {
                line: 2,
                file: Some("enc.lib".into())
            }
        );
        assert!(matches!(
            err("t\n.include loop.lib\n"),
            Error::Parse { line: 1, .. }
        ));
        // Analyses in a model file, or in a subcircuit, are refused.
        let e = read_with_files(".tran 1 2\n", false).unwrap_err();
        assert_eq!(
            e,
            Error::Unsupported {
                line: 1,
                what: "an analysis in a model file".into(),
                file: None
            }
        );
        let e = read_with_files(".include an.lib\n", false).unwrap_err();
        assert_eq!(e.line(), Some(1));
        let e = err("t\n.subckt a 1\n.op\n.ends\n");
        assert_eq!(
            e,
            Error::Unsupported {
                line: 3,
                what: "an analysis in a subcircuit".into(),
                file: None
            }
        );
        let e = err("t\n.subckt a 1\n.options gmin=1\n.ends\n");
        assert_eq!(
            e,
            Error::Unsupported {
                line: 3,
                what: ".options in a subcircuit".into(),
                file: None
            }
        );
    }

    #[test]
    fn commands_the_engine_doesnt_take_are_unsupported() {
        for (text, what) in [
            (".func f(x) {x}", ".func"),
            (".ic v(1)=0", ".ic"),
            (".nodeset v(1)=0", ".nodeset"),
            (".global vdd", ".global"),
            (".model q1 ako:q2 npn", ".model ako:"),
            (".noise v(1) v1 dec 10 1 1k", ".noise"),
        ] {
            let e = read(&format!("t\n{text}\n")).unwrap_err();
            assert_eq!(
                e,
                Error::Unsupported {
                    line: 2,
                    what: what.into(),
                    file: None
                },
                "{text}"
            );
        }
    }

    /// A command after a separator (a comma, or whitespace) reads as
    /// though it began the line, and never slices the line inside a
    /// character (#1846: the fuzz target's `,.incó` panicked).
    #[test]
    fn a_command_after_a_separator_reads_its_own_rest() {
        let after = read("t\n, .temp 50\nR1 1 0 1k\n").unwrap();
        let plain = read("t\n.temp 50\nR1 1 0 1k\n").unwrap();
        assert_eq!(after, plain);
        assert!(read("t\n,.inc\u{f3}\n").is_err());
    }

    #[test]
    fn commands_that_dont_read_are_parse_errors() {
        for (text, message) in [
            (".ends", ".ends without a .subckt"),
            (".endl", ".endl without a .lib section"),
            (".dc v1 0 1 0", ".dc's step is 0"),
            (
                ".ac dec 1.5 1 10",
                ".ac's count 1.5 isn't a whole number from 1",
            ),
            (
                ".tran 1",
                ".tran needs a step and a stop, then a start and a largest step",
            ),
            (".subckt s 1", ".subckt without its .ends"),
            (".param a", ".param: a doesn't read"),
            (".model m", ".model without a name and a type"),
        ] {
            let e = read(&format!("t\n{text}\n")).unwrap_err();
            assert_eq!(
                e,
                Error::Parse {
                    line: 2,
                    message: message.into(),
                    file: None
                },
                "{text}"
            );
        }
    }
}
