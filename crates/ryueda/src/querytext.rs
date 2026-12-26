//! The query language's text form (design 1361, ryueda 19.C): what
//! people and agents type, read to exactly [`crate::query::Query`]'s
//! JSON form, and written back by [`to_text`].
//!
//! `key=value` is `{key: value}`; `key~glob` a pattern; terms separated
//! by spaces are `all`; `a | b` is `any`; `a,b` in a value is `any` (a
//! layer's list for `layer`); `!term` is `not`; parentheses group; `*` is
//! everything; `within=<length>:(…)`; a `parts search` parameter is a
//! `param` term (`capacitance>=100nF`). Values with spaces or `( ) ! , |
//! "` are quoted `"…"`, `\"` inside.

use crate::error::{Code, Error, Result};
use crate::query::{Kind, Param, Query, Side, Within};

/// The keys a query takes, as `query_invalid` lists them.
pub const KEYS: &[&str] = &[
    "net",
    "class",
    "diff_pair",
    "layer",
    "side",
    "kind",
    "footprint",
    "part",
    "finding",
    "tag",
    "value",
    "category",
    "within",
    "libcomp",
    "name",
    "pin_name",
    "pin_type",
    "idiom",
    "dnp",
    "region",
    "where",
    "in_pour",
    "via_style",
];

/// Keys whose value is a pattern, so `~` is theirs too.
const PATTERNS: &[&str] = &[
    "net",
    "diff_pair",
    "footprint",
    "part",
    "value",
    "finding",
    "libcomp",
    "name",
    "pin_name",
    "region",
];

fn invalid(term: &str, at: usize, why: impl Into<String>) -> Error {
    Error::new(Code::QueryInvalid, why.into())
        .with("term", term)
        .with("at", at)
}

/// `text` as a query.
pub fn parse(text: &str) -> Result<Query> {
    let mut p = Parser { s: text, i: 0 };
    p.ws();
    if p.i == p.s.len() {
        return Err(invalid(
            "",
            0,
            "an empty query: say what to select, or * for everything",
        ));
    }
    let q = p.alternatives()?;
    p.ws();
    if p.i < p.s.len() {
        let rest = &p.s[p.i..];
        let term = rest.split_whitespace().next().unwrap_or(rest);
        return Err(invalid(term, p.i, format!("{term} doesn't close anything")));
    }
    q.check()?;
    Ok(q)
}

struct Parser<'a> {
    s: &'a str,
    i: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.s[self.i..].chars().next()
    }

    fn ws(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.i += self.peek().map_or(0, char::len_utf8);
        }
    }

    /// `seq ('|' seq)*`.
    fn alternatives(&mut self) -> Result<Query> {
        let mut v = vec![self.sequence()?];
        loop {
            self.ws();
            if self.peek() == Some('|') {
                self.i += 1;
                self.ws();
                v.push(self.sequence()?);
            } else {
                break;
            }
        }
        Ok(if v.len() == 1 {
            v.pop().expect("one")
        } else {
            Query::Any(v)
        })
    }

    /// `item (ws item)*`, up to `|`, `)` or the end.
    fn sequence(&mut self) -> Result<Query> {
        let mut v = vec![self.item()?];
        loop {
            self.ws();
            match self.peek() {
                None | Some('|') | Some(')') => break,
                _ => v.push(self.item()?),
            }
        }
        Ok(if v.len() == 1 {
            v.pop().expect("one")
        } else {
            Query::All(v)
        })
    }

    fn item(&mut self) -> Result<Query> {
        let start = self.i;
        match self.peek() {
            Some('!') => {
                self.i += 1;
                Ok(Query::Not(Box::new(self.item()?)))
            }
            Some('(') => {
                self.i += 1;
                self.ws();
                let q = self.alternatives()?;
                self.ws();
                if self.peek() != Some(')') {
                    let term = &self.s[start..];
                    return Err(invalid(term.trim_end(), start, "a ( isn't closed"));
                }
                self.i += 1;
                Ok(q)
            }
            Some('*') => {
                self.i += 1;
                Ok(Query::Everything(true))
            }
            _ => self.term(),
        }
    }

    /// `key op value`.
    fn term(&mut self) -> Result<Query> {
        let start = self.i;
        let key_end = self.s[start..]
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .map_or(self.s.len(), |n| start + n);
        let key = &self.s[start..key_end];
        let rest = &self.s[key_end..];
        let op = ["<=", ">=", "=", "~"]
            .into_iter()
            .find(|o| rest.starts_with(o))
            .ok_or_else(|| {
                let term = self.s[start..].split_whitespace().next().unwrap_or("");
                invalid(
                    term,
                    start,
                    format!(
                        "{term} isn't a term: key=value, key~pattern, or a parameter's comparison"
                    ),
                )
            })?;
        self.i = key_end + op.len();
        let value = if key == "within" {
            self.within_value(start)?
        } else {
            let (text, quoted) = self.value(start)?;
            Value::Text(text, quoted)
        };
        let term = self.s[start..self.i].to_owned();
        build(key, op, value, &term, start)
    }

    /// A plain or quoted value, up to whitespace, `)` or `|`, and
    /// whether it was quoted (a quoted value is one value, commas and
    /// all).
    fn value(&mut self, start: usize) -> Result<(String, bool)> {
        if self.peek() == Some('"') {
            self.i += 1;
            let mut out = String::new();
            loop {
                match self.peek() {
                    None => return Err(invalid(&self.s[start..], start, "a quote isn't closed")),
                    Some('"') => {
                        self.i += 1;
                        return Ok((out, true));
                    }
                    // `\"` is a quote and `\\` a backslash, inside quotes.
                    Some('\\') if self.s[self.i + 1..].starts_with(['"', '\\']) => {
                        out.push(self.s[self.i + 1..].chars().next().expect("a char"));
                        self.i += 2;
                    }
                    Some(c) => {
                        out.push(c);
                        self.i += c.len_utf8();
                    }
                }
            }
        }
        let end = self.s[self.i..]
            .find(|c: char| c.is_whitespace() || c == ')' || c == '|')
            .map_or(self.s.len(), |n| self.i + n);
        let v = self.s[self.i..end].to_owned();
        self.i = end;
        Ok((v, false))
    }

    /// `<length>:item`.
    fn within_value(&mut self, start: usize) -> Result<Value> {
        let colon = self.s[self.i..].find(':').map(|n| self.i + n);
        let Some(colon) = colon else {
            let term = self.s[start..].split_whitespace().next().unwrap_or("");
            return Err(invalid(term, start, "within is within=<length>:(query)"));
        };
        let length = self.s[self.i..colon].to_owned();
        self.i = colon + 1;
        let of = self.item()?;
        let nm =
            crate::coord::nm(&serde_json::json!(length), crate::units::Unit::Mm).map_err(|_| {
                invalid(
                    &self.s[start..self.i],
                    start,
                    format!("{length} isn't a length such as 0.25mm"),
                )
            })?;
        Ok(Value::Within(nm, of))
    }
}

enum Value {
    Text(String, bool),
    Within(i64, Query),
}

fn build(key: &str, op: &str, value: Value, term: &str, at: usize) -> Result<Query> {
    let text = match value {
        Value::Within(distance_nm, of) => {
            return Ok(Query::Within(Within {
                distance_nm,
                of: Box::new(of),
                near: None,
            }));
        }
        Value::Text(t, q) => (t, q),
    };
    let (text, quoted) = text;
    if text.is_empty() && !quoted {
        return Err(invalid(term, at, format!("{key} needs a value")));
    }
    if ryueda_parts::param::VOCABULARY
        .iter()
        .any(|(n, _, _)| *n == key)
    {
        return Ok(Query::Param(Param {
            name: key.into(),
            op: op.into(),
            value: text,
        }));
    }
    if !KEYS.contains(&key) {
        return Err(
            invalid(term, at, format!("{key} isn't a key a query takes")).with("keys", KEYS),
        );
    }
    if op == "<=" || op == ">=" {
        return Err(invalid(term, at, format!("{key} is compared with = or ~")));
    }
    if op == "~" && !PATTERNS.contains(&key) {
        return Err(invalid(term, at, format!("{key} takes =, not ~")));
    }
    if key == "layer" {
        if quoted {
            return Ok(Query::Layer(vec![text]));
        }
        return Ok(Query::Layer(text.split(',').map(str::to_owned).collect()));
    }
    let one = |v: &str| -> Result<Query> {
        Ok(match key {
            "net" => Query::Net(v.into()),
            "class" => Query::Class(v.into()),
            "diff_pair" => Query::DiffPair(v.into()),
            "footprint" => Query::Footprint(v.into()),
            "part" => Query::Part(v.into()),
            "finding" => Query::Finding(v.into()),
            "tag" => Query::Tag(v.into()),
            "value" => Query::Value(v.into()),
            "category" => Query::Category(v.into()),
            "libcomp" => Query::Libcomp(v.into()),
            "name" => Query::Name(v.into()),
            "pin_name" => Query::PinName(v.into()),
            "pin_type" => Query::PinType(v.into()),
            "idiom" => Query::Idiom(v.into()),
            "region" => Query::Region(v.into()),
            "touching" => Query::Touching(v.into()),
            "via_style" => Query::ViaStyle(v.into()),
            "in_pour" => match v {
                "true" => Query::InPour(true),
                _ => {
                    return Err(invalid(
                        term,
                        at,
                        "in_pour is true; !in_pour=true for outside",
                    ));
                }
            },
            "where" => Query::Where(v.into()),
            "dnp" => match v {
                "true" => Query::Dnp(true),
                "false" => Query::Dnp(false),
                _ => return Err(invalid(term, at, "dnp is true or false")),
            },
            "side" => match v {
                "top" => Query::Side(Side::Top),
                "bottom" => Query::Side(Side::Bottom),
                _ => return Err(invalid(term, at, "side is top or bottom")),
            },
            "kind" => Query::Kind(Kind::parse(v).ok_or_else(|| {
                invalid(term, at, format!("{v} isn't a kind")).with(
                    "kinds",
                    Kind::ALL.iter().map(|k| k.as_str()).collect::<Vec<_>>(),
                )
            })?),
            _ => unreachable!("a key KEYS lists"),
        })
    };
    let parts: Vec<&str> = if quoted {
        vec![text.as_str()]
    } else {
        text.split(',').collect()
    };
    if parts.len() == 1 {
        one(&text)
    } else {
        Ok(Query::Any(
            parts.into_iter().map(one).collect::<Result<_>>()?,
        ))
    }
}

/// `q` in the text form; [`parse`] reads it back to `q`.
pub fn to_text(q: &Query) -> String {
    match q {
        Query::Any(v) => {
            if let Some(list) = same_key(v) {
                return list;
            }
            v.iter()
                .map(|x| grouped(x, true))
                .collect::<Vec<_>>()
                .join(" | ")
        }
        Query::All(v) => v
            .iter()
            .map(|x| grouped(x, false))
            .collect::<Vec<_>>()
            .join(" "),
        _ => grouped(q, false),
    }
}

/// One item: an `all` in parentheses, an `any` too unless `in_any`.
fn grouped(q: &Query, in_any: bool) -> String {
    match q {
        Query::All(_) if in_any => format!("({})", to_text(q)),
        Query::All(_) => format!("({})", to_text(q)),
        Query::Any(v) if same_key(v).is_some() => to_text(q),
        Query::Any(_) => format!("({})", to_text(q)),
        Query::Not(x) => format!("!{}", grouped(x, false)),
        Query::Everything(_) => "*".into(),
        Query::Layer(ls) => format!(
            "layer={}",
            ls.iter().map(|l| quoted(l)).collect::<Vec<_>>().join(",")
        ),
        Query::Side(s) => format!("side={}", if *s == Side::Top { "top" } else { "bottom" }),
        Query::Kind(k) => format!("kind={}", k.as_str()),
        Query::Dnp(b) => format!("dnp={b}"),
        Query::InPour(b) => format!("in_pour={b}"),
        Query::Param(p) => format!("{}{}{}", p.name, p.op, quoted(&p.value)),
        Query::Within(w) => format!("within={}:{}", mm(w.distance_nm), paren(&w.of)),
        other => {
            let (k, v) = pair(other).expect("a one-value term");
            format!("{k}={}", quoted(v))
        }
    }
}

/// `of` in parentheses always, so `within=…:(…)` reads one way.
fn paren(q: &Query) -> String {
    match q {
        Query::All(_) | Query::Any(_) => format!("({})", to_text(q)),
        _ => format!("({})", grouped(q, false)),
    }
}

/// A one-value term's key and value.
fn pair(q: &Query) -> Option<(&'static str, &str)> {
    Some(match q {
        Query::Net(v) => ("net", v),
        Query::Class(v) => ("class", v),
        Query::DiffPair(v) => ("diff_pair", v),
        Query::Footprint(v) => ("footprint", v),
        Query::Part(v) => ("part", v),
        Query::Finding(v) => ("finding", v),
        Query::Tag(v) => ("tag", v),
        Query::Value(v) => ("value", v),
        Query::Category(v) => ("category", v),
        Query::Libcomp(v) => ("libcomp", v),
        Query::Name(v) => ("name", v),
        Query::PinName(v) => ("pin_name", v),
        Query::PinType(v) => ("pin_type", v),
        Query::Idiom(v) => ("idiom", v),
        Query::Region(v) => ("region", v),
        Query::Touching(v) => ("touching", v),
        Query::ViaStyle(v) => ("via_style", v),
        Query::Where(v) => ("where", v),
        _ => return None,
    })
}

/// `key=a,b` when every member is one key's one-value term (two or
/// more), as [`parse`] reads `a,b`.
fn same_key(v: &[Query]) -> Option<String> {
    if v.len() < 2 {
        return None;
    }
    let first = pair(&v[0])?.0;
    let mut vals = Vec::new();
    for q in v {
        let (k, x) = pair(q)?;
        if k != first || quoted(x) != x {
            return None;
        }
        vals.push(quoted(x));
    }
    Some(format!("{first}={}", vals.join(",")))
}

fn quoted(v: &str) -> String {
    if !v.is_empty()
        && !v
            .chars()
            .any(|c| c.is_whitespace() || "()!,|\"\\".contains(c))
    {
        v.to_owned()
    } else {
        format!("\"{}\"", v.replace('\\', "\\\\").replace('"', "\\\""))
    }
}

/// Nanometres as millimetres, exactly (`250000` is `0.25mm`).
fn mm(nm: i64) -> String {
    let sign = if nm < 0 { "-" } else { "" };
    let n = nm.unsigned_abs();
    let frac = format!("{:06}", n % 1_000_000);
    let frac = frac.trim_end_matches('0');
    if frac.is_empty() {
        format!("{sign}{}mm", n / 1_000_000)
    } else {
        format!("{sign}{}.{frac}mm", n / 1_000_000)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn j(text: &str) -> serde_json::Value {
        serde_json::to_value(parse(text).unwrap_or_else(|e| panic!("{text}: {e:?}"))).unwrap()
    }

    #[test]
    fn the_designs_examples_read_as_their_json() {
        assert_eq!(
            j("kind=via net=GND layer=in1"),
            json!({"all": [{"kind": "via"}, {"net": "GND"}, {"layer": ["in1"]}]})
        );
        assert_eq!(
            j("within=0.25mm:(kind=smd_pad)"),
            json!({"within": {"distance_nm": 250000, "of": {"kind": "smd_pad"}}})
        );
        assert_eq!(j("net~USB_*"), json!({"net": "USB_*"}));
        assert_eq!(j("net=a,b"), json!({"any": [{"net": "a"}, {"net": "b"}]}));
        assert_eq!(j("layer=top,in1"), json!({"layer": ["top", "in1"]}));
        assert_eq!(j("!kind=via"), json!({"not": {"kind": "via"}}));
        assert_eq!(
            j("kind=track (net=GND | class=power)"),
            json!({"all": [{"kind": "track"}, {"any": [{"net": "GND"}, {"class": "power"}]}]})
        );
        assert_eq!(j("*"), json!({"everything": true}));
        assert_eq!(
            j("capacitance>=100nF"),
            json!({"param": {"name": "capacitance", "op": ">=", "value": "100nF"}})
        );
        assert_eq!(j("value=\"4k7 1%\""), json!({"value": "4k7 1%"}));
        assert_eq!(j("tag=dnp"), json!({"tag": "dnp"}));
        assert_eq!(j("finding~drc_*"), json!({"finding": "drc_*"}));
    }

    #[test]
    fn what_doesnt_read_names_its_term() {
        for (text, term) in [
            ("colour=red", "colour=red"),
            ("kind=teapot", "kind=teapot"),
            ("kind~via", "kind~via"),
            ("net=", "net="),
            ("(kind=via", "(kind=via"),
            ("kind=via)", ")"),
            ("", ""),
            ("within=lots:(kind=via)", "within=lots:(kind=via)"),
        ] {
            let e = parse(text).unwrap_err();
            assert_eq!(e.code, crate::error::Code::QueryInvalid, "{text}");
            assert_eq!(e.details["term"], json!(term), "{text}: {e:?}");
        }
        let e = parse("colour=red").unwrap_err();
        assert!(
            e.details["keys"]
                .as_array()
                .unwrap()
                .contains(&json!("net"))
        );
        let e = parse("kind=teapot").unwrap_err();
        assert!(
            e.details["kinds"]
                .as_array()
                .unwrap()
                .contains(&json!("smd_pad"))
        );
    }

    #[test]
    fn to_text_reads_back_to_the_same_query() {
        for text in [
            "kind=via net=GND layer=in1",
            "within=0.25mm:(kind=smd_pad)",
            "within=0.25mm:(kind=smd_pad net=GND)",
            "net=a,b",
            "!(kind=via | kind=track)",
            "kind=track (net=GND | class=power) !tag=dnp",
            "value=\"4k7 1%\"",
            "capacitance>=100nF voltage_rating>=16V",
            "*",
            "part=U# side=bottom",
        ] {
            let q = parse(text).unwrap();
            let back = to_text(&q);
            assert_eq!(parse(&back).unwrap(), q, "{text} -> {back}");
        }
        assert_eq!(
            to_text(&parse("kind=via  net=GND").unwrap()),
            "kind=via net=GND"
        );
        // Backslashes and quotes in a value print back escaped (the
        // fuzz target's first find).
        for v in [r"a\", r#"a\"b("#, r"(\", r#"x"y"#, r"a\\b c"] {
            let q = Query::Net(v.to_owned());
            let back = to_text(&q);
            assert_eq!(parse(&back).unwrap(), q, "{v:?} -> {back}");
        }
    }
}
