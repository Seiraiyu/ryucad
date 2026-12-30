//! KiCad's custom rule conditions (`A.NetClass == 'HV' && !B.inDiffPair('*')`,
//! KiCad 9's rule syntax) as rule scopes (ryueda 16.J): what the item
//! judged must be, and what the one it is judged against. A clause no
//! query of ryueda's says is named, never approximated.

use crate::query::{Kind, Query};

/// What a condition asks of `A` and of `B`; `None` is anything.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scopes {
    pub a: Option<Query>,
    pub b: Option<Query>,
}

/// What a condition's names mean on a board: classes and nets by KiCad's
/// patterns, layers, parts, and the rooms standing for courtyards and
/// rule areas.
pub trait Names {
    fn classes(&self, pattern: &str) -> Vec<String>;
    fn nets(&self, pattern: &str) -> Vec<String>;
    /// A copper layer's position names (`F.Cu`, `In2.Cu`, `*.Cu`, a
    /// pattern, or a rule's `outer` and `inner`).
    fn layers(&self, name: &str) -> Vec<String>;
    /// The parts whose `by` matches.
    fn parts(&self, by: By, pattern: &str) -> Vec<String>;
    /// The room over a part's courtyard.
    fn courtyard(&self, part: &str) -> Option<String>;
    /// The part a [`Names::courtyard`] room is over.
    fn part_of(&self, room: &str) -> Option<String>;
    /// The rooms of the areas of a name, each with its copper layers.
    fn area(&self, name: &str) -> Vec<(String, Vec<String>)>;
    /// The drill of a via of diameter `d` whose rule says none.
    fn drill_of(&self, d: i64) -> i64 {
        d / 2
    }
}

/// What a condition picks parts by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    Reference,
    Footprint,
    Class,
    Group,
    Sheet,
}

/// KiCad's string match: case aside, `*` any run and `?` any character.
pub fn glob(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let (mut i, mut j) = (0, 0);
    let mut back: Option<(usize, usize)> = None;
    while j < t.len() {
        if i < p.len() && p[i] == '*' {
            back = Some((i, j));
            i += 1;
        } else if i < p.len() && (p[i] == '?' || p[i] == t[j]) {
            i += 1;
            j += 1;
        } else if let Some((bi, bj)) = back {
            (i, j) = (bi + 1, bj + 1);
            back = Some((bi, bj + 1));
        } else {
            return false;
        }
    }
    p[i..].iter().all(|c| *c == '*')
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Word(String),
    Str(String),
    Op(&'static str),
    Other,
}

fn lex(s: &str) -> Vec<(Tok, usize)> {
    const OPS: [&str; 13] = [
        "&&", "||", "==", "!=", "<=", ">=", "!", "(", ")", ".", ",", "<", ">",
    ];
    let mut out = Vec::new();
    let mut i = 0;
    'next: while let Some(c) = s[i..].chars().next() {
        if c.is_whitespace() {
            i += c.len_utf8();
            continue;
        }
        if c == '\'' || c == '"' {
            match s[i + 1..].find(c) {
                Some(n) => {
                    out.push((Tok::Str(s[i + 1..i + 1 + n].to_owned()), i));
                    i += n + 2;
                }
                None => {
                    out.push((Tok::Other, i));
                    break;
                }
            }
            continue;
        }
        for op in OPS {
            if s[i..].starts_with(op) {
                out.push((Tok::Op(op), i));
                i += op.len();
                continue 'next;
            }
        }
        if c.is_alphanumeric() || c == '_' {
            let n = s[i..]
                .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                .unwrap_or(s.len() - i);
            out.push((Tok::Word(s[i..i + n].to_owned()), i));
            i += n;
            continue;
        }
        out.push((Tok::Other, i));
        i += c.len_utf8();
    }
    out
}

/// The deepest a condition's parentheses and `!`s go.
const DEPTH: usize = 64;

struct Parser<'a> {
    src: &'a str,
    toks: Vec<(Tok, usize)>,
    at: usize,
    depth: usize,
    names: &'a dyn Names,
}

/// `condition` as scopes, or the first clause ryueda can't say.
pub fn scopes(condition: &str, names: &dyn Names) -> Result<Scopes, String> {
    let mut p = Parser {
        src: condition,
        toks: lex(condition),
        at: 0,
        depth: 0,
        names,
    };
    if p.toks.is_empty() {
        return Ok(Scopes::default());
    }
    let s = p.or()?;
    if p.at != p.toks.len() {
        return Err(p.from(p.at));
    }
    Ok(s)
}

/// Both of two asked of one side.
pub(super) fn both(x: Option<Query>, y: Option<Query>) -> Option<Query> {
    match (x, y) {
        (Some(Query::All(mut v)), Some(q)) => {
            v.push(q);
            Some(Query::All(v))
        }
        (Some(p), Some(q)) => Some(Query::All(vec![p, q])),
        (p, q) => p.or(q),
    }
}

fn any(mut v: Vec<Query>) -> Query {
    if v.len() == 1 {
        v.remove(0)
    } else {
        Query::Any(v)
    }
}

impl Parser<'_> {
    fn op(&mut self, op: &str) -> bool {
        let hit = matches!(self.toks.get(self.at), Some((Tok::Op(o), _)) if *o == op);
        self.at += usize::from(hit);
        hit
    }

    /// The source from token `a` on, to before token `b`.
    fn clause(&self, a: usize, b: usize) -> String {
        let of = |i: usize| self.toks.get(i).map_or(self.src.len(), |t| t.1);
        self.src[of(a)..of(b)].trim().to_owned()
    }

    fn from(&self, a: usize) -> String {
        self.clause(a, self.toks.len())
    }

    fn or(&mut self) -> Result<Scopes, String> {
        let start = self.at;
        let mut v = vec![self.and()?];
        while self.op("||") {
            v.push(self.and()?);
        }
        if v.len() == 1 {
            return Ok(v.remove(0));
        }
        // Either of two items, asked the same: that of one of them, as
        // ryueda takes a rule for a pair either way round.
        let one = |s: &Scopes| match (&s.a, &s.b) {
            (Some(q), None) => Some((true, q.clone())),
            (None, Some(q)) => Some((false, q.clone())),
            _ => None,
        };
        let sides: Option<Vec<(bool, Query)>> = v.iter().map(one).collect();
        let Some(sides) = sides else {
            return Err(self.clause(start, self.at));
        };
        let of = |a: bool| -> Vec<Query> {
            sides
                .iter()
                .filter(|(x, _)| *x == a)
                .map(|(_, q)| q.clone())
                .collect()
        };
        let (a, b) = (of(true), of(false));
        if b.is_empty() {
            Ok(Scopes {
                a: Some(any(a)),
                b: None,
            })
        } else if a.is_empty() {
            Ok(Scopes {
                a: None,
                b: Some(any(b)),
            })
        } else if a == b {
            Ok(Scopes {
                a: Some(any(a)),
                b: None,
            })
        } else {
            Err(self.clause(start, self.at))
        }
    }

    fn and(&mut self) -> Result<Scopes, String> {
        let mut s = self.not()?;
        while self.op("&&") {
            let t = self.not()?;
            s = Scopes {
                a: both(s.a, t.a),
                b: both(s.b, t.b),
            };
        }
        Ok(s)
    }

    fn not(&mut self) -> Result<Scopes, String> {
        let start = self.at;
        if self.depth >= DEPTH {
            return Err(self.from(start));
        }
        self.depth += 1;
        let out = if self.op("!") {
            match self.not()? {
                Scopes {
                    a: Some(q),
                    b: None,
                } => Ok(Scopes {
                    a: Some(Query::Not(Box::new(q))),
                    b: None,
                }),
                Scopes {
                    a: None,
                    b: Some(q),
                } => Ok(Scopes {
                    a: None,
                    b: Some(Query::Not(Box::new(q))),
                }),
                _ => Err(self.clause(start, self.at)),
            }
        } else if self.op("(") {
            let s = self.or()?;
            if self.op(")") {
                Ok(s)
            } else {
                Err(self.from(start))
            }
        } else {
            self.atom()
        };
        self.depth -= 1;
        out
    }

    fn word(&mut self) -> Option<String> {
        let Some((Tok::Word(w), _)) = self.toks.get(self.at) else {
            return None;
        };
        let w = w.clone();
        self.at += 1;
        Some(w)
    }

    fn string(&mut self) -> Option<String> {
        let Some((Tok::Str(w), _)) = self.toks.get(self.at) else {
            return None;
        };
        let w = w.clone();
        self.at += 1;
        Some(w)
    }

    /// Past the clause that starts at `start`: to the next `&&`, `||` or
    /// closing parenthesis of its own level.
    fn skip(&mut self, start: usize) -> String {
        let mut depth = 0;
        self.at = start;
        while let Some((t, _)) = self.toks.get(self.at) {
            match t {
                Tok::Op("(") => depth += 1,
                Tok::Op(")") if depth == 0 => break,
                Tok::Op(")") => depth -= 1,
                Tok::Op("&&" | "||") if depth == 0 => break,
                _ => {}
            }
            self.at += 1;
        }
        self.clause(start, self.at)
    }

    fn atom(&mut self) -> Result<Scopes, String> {
        let start = self.at;
        let read = self.read();
        match read {
            Some((side_a, q)) => Ok(if side_a {
                Scopes {
                    a: Some(q),
                    b: None,
                }
            } else {
                Scopes {
                    a: None,
                    b: Some(q),
                }
            }),
            None => Err(self.skip(start)),
        }
    }

    /// `A.NetClass == 'x'` or `A.inDiffPair('x')`: its side, and its query.
    fn read(&mut self) -> Option<(bool, Query)> {
        let side_a = match self.word()?.as_str() {
            "A" | "a" => true,
            "B" | "b" => false,
            _ => return None,
        };
        if !self.op(".") {
            return None;
        }
        let name = self.word()?;
        if self.op("(") {
            let arg = self.string()?;
            return self
                .op(")")
                .then(|| self.function(&name, &arg))
                .flatten()
                .map(|q| (side_a, q));
        }
        let equal = if self.op("==") {
            true
        } else if self.op("!=") {
            false
        } else {
            return None;
        };
        let value = self.string()?;
        let q = self.property(&name, &value)?;
        Some((side_a, if equal { q } else { Query::Not(Box::new(q)) }))
    }

    fn class(&self, pattern: &str) -> Option<Query> {
        // `Default` is no class of ryueda's: a net of none.
        if pattern.eq_ignore_ascii_case("Default") {
            let all = self.names.classes("*");
            return Some(if all.is_empty() {
                Query::Everything(true)
            } else {
                Query::Not(Box::new(any(all.into_iter().map(Query::Class).collect())))
            });
        }
        let v = self.names.classes(pattern);
        (!v.is_empty()).then(|| any(v.into_iter().map(Query::Class).collect()))
    }

    fn layer(&self, name: &str) -> Option<Query> {
        let v = self.names.layers(name);
        (!v.is_empty()).then_some(Query::Layer(v))
    }

    fn property(&self, name: &str, value: &str) -> Option<Query> {
        let v = value.trim();
        match name.to_ascii_lowercase().as_str() {
            "netclass" => self.class(v),
            "netname" | "net" => {
                let n = self.names.nets(v);
                (!n.is_empty()).then(|| any(n.into_iter().map(Query::Net).collect()))
            }
            "type" => Some(match v.to_ascii_lowercase().as_str() {
                "track" => Query::Any(vec![Query::Kind(Kind::Track), Query::Kind(Kind::Arc)]),
                "via" => Query::Kind(Kind::Via),
                "pad" => Query::Kind(Kind::Pad),
                "zone" => Query::Kind(Kind::Pour),
                "text" => Query::Kind(Kind::Text),
                "graphic" => Query::Kind(Kind::Graphic),
                _ => return None,
            }),
            "pad_type" => Some(Query::Kind(match v.to_ascii_lowercase().as_str() {
                "smd" => Kind::SmdPad,
                "through-hole" => Kind::ThPad,
                _ => return None,
            })),
            "layer" => self.layer(v),
            "reference" => self.parts(By::Reference, v),
            "component_class" | "componentclass" => self.parts(By::Class, v),
            "footprint" | "library_link" => self.parts(By::Footprint, v),
            _ => None,
        }
    }

    fn parts(&self, by: By, pattern: &str) -> Option<Query> {
        let v = self.names.parts(by, pattern);
        (!v.is_empty()).then(|| any(v.into_iter().map(Query::Part).collect()))
    }

    /// Inside the areas of a name, on their layers.
    fn areas(&self, name: &str, of: fn(String) -> Query) -> Option<Query> {
        let v = self.names.area(name);
        (!v.is_empty()).then(|| {
            any(v
                .into_iter()
                .map(|(room, on)| Query::All(vec![of(room), Query::Layer(on)]))
                .collect())
        })
    }

    fn function(&self, name: &str, arg: &str) -> Option<Query> {
        let arg = arg.trim();
        match name.to_ascii_lowercase().as_str() {
            "hasnetclass" | "hasexactnetclass" => self.class(arg),
            "existsonlayer" => self.layer(arg),
            "indiffpair" => {
                if arg == "*" {
                    return Some(Query::DiffPair("*".to_owned()));
                }
                let mut n: Vec<String> = Vec::new();
                for end in ["", "_P", "_N", "+", "-"] {
                    n.extend(self.names.nets(&format!("{arg}{end}")));
                }
                n.sort();
                n.dedup();
                (!n.is_empty()).then(|| {
                    Query::All(vec![
                        Query::DiffPair("*".to_owned()),
                        any(n.into_iter().map(Query::Net).collect()),
                    ])
                })
            }
            "memberoffootprint" => self.parts(By::Reference, arg),
            "hascomponentclass" => self.parts(By::Class, arg),
            "memberofgroup" | "memberof" => self.parts(By::Group, arg),
            "memberofsheet" => self.parts(By::Sheet, arg),
            // KiCad's `inside` and `intersects` are one test, met by any
            // overlap.
            "insidecourtyard" | "intersectscourtyard" => {
                let v: Option<Vec<Query>> = self
                    .names
                    .parts(By::Reference, arg)
                    .iter()
                    .map(|p| self.names.courtyard(p).map(Query::Touching))
                    .collect();
                v.filter(|v| !v.is_empty()).map(any)
            }
            "insidearea" | "intersectsarea" => self.areas(arg, Query::Touching),
            "enclosedbyarea" => self.areas(arg, Query::Region),
            _ => None,
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// A board of three classes, five nets and two parts.
    pub(crate) struct Demo;

    impl Names for Demo {
        fn classes(&self, p: &str) -> Vec<String> {
            pick(&["45Ohm-se", "90Ohm-diff", "HV"], p)
        }
        fn nets(&self, p: &str) -> Vec<String> {
            pick(&["GND", "USB_P", "USB_N", "/a/SDA", "HV+"], p)
        }
        fn layers(&self, n: &str) -> Vec<String> {
            match n {
                "outer" => vec!["top".into(), "bottom".into()],
                "inner" => vec!["in1".into(), "in2".into()],
                _ => [
                    ("F.Cu", "top"),
                    ("In1.Cu", "in1"),
                    ("In2.Cu", "in2"),
                    ("B.Cu", "bottom"),
                ]
                .iter()
                .filter(|(k, _)| glob(n, k))
                .map(|(_, l)| (*l).to_owned())
                .collect(),
            }
        }
        fn parts(&self, by: By, p: &str) -> Vec<String> {
            match by {
                By::Reference => pick(&["U2", "U7", "R1"], p),
                By::Sheet if p == "/power/" => vec!["R1".into()],
                By::Class if p == "hot" => vec!["U2".into(), "R1".into()],
                By::Footprint if p == "Lib:R*" => vec!["R1".into()],
                _ => Vec::new(),
            }
        }
        fn courtyard(&self, p: &str) -> Option<String> {
            p.starts_with('U').then(|| format!("courtyard {p}"))
        }
        fn part_of(&self, room: &str) -> Option<String> {
            room.strip_prefix("courtyard ").map(str::to_owned)
        }
        fn area(&self, n: &str) -> Vec<(String, Vec<String>)> {
            pick(&["Antenna"], n)
                .into_iter()
                .map(|n| (n, vec!["top".into()]))
                .collect()
        }
    }

    fn pick(of: &[&str], p: &str) -> Vec<String> {
        of.iter()
            .filter(|x| glob(p, x))
            .map(|x| (*x).to_owned())
            .collect()
    }

    #[test]
    fn kicads_patterns_match_as_kicads() {
        for (p, t, want) in [
            ("*45Ohm-se*", "45ohm-SE", true),
            ("USB_?", "USB_P", true),
            ("USB_?", "USB_", false),
            ("*", "", true),
            ("a*b*c", "axxbyyc", true),
            ("a*b*c", "axxbyy", false),
            ("", "x", false),
        ] {
            assert_eq!(glob(p, t), want, "{p} on {t}");
        }
    }

    #[test]
    fn every_condition_word_maps_or_names_its_clause() {
        let class = |c: &str| Query::Class(c.into());
        let net = |n: &str| Query::Net(n.into());
        let kind = Query::Kind;
        let a = |q: Query| Ok((Some(q), None));
        let not = |q: Query| Query::Not(Box::new(q));
        let area = |q: Query| Query::All(vec![q, Query::Layer(vec!["top".into()])]);
        let part = |p: &str| Query::Part(p.into());
        type Want<'a> = Result<(Option<Query>, Option<Query>), &'a str>;
        let rows: Vec<(&str, Want)> = vec![
            ("", Ok((None, None))),
            ("A.NetClass == 'HV'", a(class("HV"))),
            (
                "(A.NetClass == '*Ohm*')",
                a(Query::Any(vec![class("45Ohm-se"), class("90Ohm-diff")])),
            ),
            ("A.hasNetclass('hv')", a(class("HV"))),
            ("A.NetClass != 'HV'", a(not(class("HV")))),
            (
                "A.NetClass == 'Default'",
                a(not(Query::Any(vec![
                    class("45Ohm-se"),
                    class("90Ohm-diff"),
                    class("HV"),
                ]))),
            ),
            ("A.NetClass == 'Nope'", Err("A.NetClass == 'Nope'")),
            ("A.NetName == '/a/SDA'", a(net("/a/SDA"))),
            ("A.inDiffPair('*')", a(Query::DiffPair("*".into()))),
            (
                "A.inDiffPair('USB')",
                a(Query::All(vec![
                    Query::DiffPair("*".into()),
                    Query::Any(vec![net("USB_N"), net("USB_P")]),
                ])),
            ),
            ("A.Type == 'Via'", a(kind(Kind::Via))),
            (
                "A.Type == 'Track'",
                a(Query::Any(vec![kind(Kind::Track), kind(Kind::Arc)])),
            ),
            ("A.Pad_Type == 'SMD'", a(kind(Kind::SmdPad))),
            ("A.Pad_Type == 'Through-hole'", a(kind(Kind::ThPad))),
            ("A.Via_Type == 'Micro'", Err("A.Via_Type == 'Micro'")),
            ("A.Layer == 'In1.Cu'", a(Query::Layer(vec!["in1".into()]))),
            (
                "A.existsOnLayer('F.Cu')",
                a(Query::Layer(vec!["top".into()])),
            ),
            ("A.Layer == 'F.SilkS'", Err("A.Layer == 'F.SilkS'")),
            (
                "A.memberOfFootprint('U*')",
                a(Query::Any(vec![
                    Query::Part("U2".into()),
                    Query::Part("U7".into()),
                ])),
            ),
            (
                "A.insideCourtyard('U2')",
                a(Query::Touching("courtyard U2".into())),
            ),
            (
                "A.intersectsCourtyard('R1')",
                Err("A.intersectsCourtyard('R1')"),
            ),
            (
                "A.insideArea('Antenna')",
                a(area(Query::Touching("Antenna".into()))),
            ),
            (
                "A.enclosedByArea('Antenna')",
                a(area(Query::Region("Antenna".into()))),
            ),
            ("A.memberOfSheet('/power/')", a(part("R1"))),
            (
                "A.hasComponentClass('hot')",
                a(Query::Any(vec![part("U2"), part("R1")])),
            ),
            ("A.Reference == 'R?'", a(part("R1"))),
            ("A.Library_Link == 'Lib:R*'", a(part("R1"))),
            ("A.memberOf('group')", Err("A.memberOf('group')")),
            ("A.isPlated()", Err("A.isPlated()")),
            ("A.Hole_Size_X > 1mm", Err("A.Hole_Size_X > 1mm")),
            ("A.NetClass != B.NetClass", Err("A.NetClass != B.NetClass")),
            ("L == 'F.Cu'", Err("L == 'F.Cu'")),
            (
                "A.NetClass == 'HV' && B.Type == 'Pad'",
                Ok((Some(class("HV")), Some(kind(Kind::Pad)))),
            ),
            ("A.NetClass == 'HV' || B.NetClass == 'HV'", a(class("HV"))),
            (
                "A.NetClass == 'HV' || B.Type == 'Pad'",
                Err("A.NetClass == 'HV' || B.Type == 'Pad'"),
            ),
            (
                "!(A.Type == 'Via') && A.NetClass == 'HV'",
                a(Query::All(vec![not(kind(Kind::Via)), class("HV")])),
            ),
            (
                "A.NetClass == 'HV' && A.isBlindBuriedVia()",
                Err("A.isBlindBuriedVia()"),
            ),
            ("A.NetClass == 'HV' &&", Err("")),
            ("A.NetClass == 'HV", Err("A.NetClass == 'HV")),
        ];
        for (text, want) in rows {
            let got = scopes(text, &Demo).map(|s| (s.a, s.b));
            assert_eq!(got, want.map_err(str::to_owned), "{text}");
        }
        let deep = "!".repeat(5_000) + "A.Type == 'Via'";
        assert!(scopes(&deep, &Demo).is_err());
        let deep = "(".repeat(5_000) + "A.Type == 'Via'";
        assert!(scopes(&deep, &Demo).is_err());
    }
}
