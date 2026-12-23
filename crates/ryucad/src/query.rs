//! Picking faces and edges by geometry (#1636, design 1524): a query
//! such as `type=circle radius=30mm z=12mm` filters a part's faces or
//! edges as `inspect` reports them. `inspect --edges/--faces` lists what
//! one matches; `query:<query>`, wherever a reference is taken, is
//! resolved when written to the stable names it matches, and the file
//! keeps the names, never the query.
//!
//! Every comparison is within the linear or angular resolution, or the
//! entity's own tolerance where larger, so a query never asks a float to
//! equal another.

use crate::doc::id::Id;
use crate::error::{Code, Error, Result};
use crate::expr::Env;
use crate::units::{Quantity, Unit};
use ryukei::geom::Vector3;

/// The prefix that makes a reference a query.
pub const PREFIX: &str = "query:";

/// Faces or edges.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Face,
    Edge,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Face => "face",
            Kind::Edge => "edge",
        }
    }
}

/// A coordinate term: a value in metres, or the part's least or greatest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Coord {
    At(f64),
    Min,
    Max,
}

/// A parsed query. Every term left out matches anything.
#[derive(Clone, Debug, PartialEq)]
pub struct Query {
    pub text: String,
    pub kind: Kind,
    /// `inspect`'s type name: line, circle, ellipse, nurbs, other;
    /// plane, cylinder, cone, sphere, torus, nurbs, other.
    pub ty: Option<String>,
    pub radius: Option<f64>,
    pub length: Option<f64>,
    pub normal: Option<Vector3>,
    pub axis: Option<Vector3>,
    pub parallel: Option<Vector3>,
    pub at: [Option<Coord>; 3],
    pub feature: Option<Id>,
    pub solid: Option<Id>,
}

const EDGE_TYPES: [&str; 3] = ["line", "circle", "ellipse"];
const FACE_TYPES: [&str; 5] = ["plane", "cylinder", "cone", "sphere", "torus"];
const EITHER_TYPES: [&str; 2] = ["nurbs", "other"];
/// The words and keys a query takes.
const KEYS: [&str; 13] = [
    "edge", "face", "type", "radius", "length", "normal", "axis", "parallel", "x", "y", "z",
    "feature", "solid",
];

/// A query that doesn't read: `term` is the one at fault.
fn bad(text: &str, term: &str, why: impl std::fmt::Display) -> Error {
    Error::new(
        Code::QueryInvalid,
        format!("bad query {text:?}: {why} (it takes {})", KEYS.join(", ")),
    )
    .with("query", text)
    .with("term", term)
    .with("keys", KEYS)
}

/// `text`'s terms, split on spaces and commas outside brackets.
fn terms(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut depth, mut start) = (0usize, 0usize);
    for (i, c) in text.char_indices() {
        match c {
            '[' | '(' => depth += 1,
            ']' | ')' => depth = depth.saturating_sub(1),
            ' ' | '\t' | ',' if depth == 0 => {
                if start < i {
                    out.push(&text[start..i]);
                }
                start = i + 1;
            }
            _ => {}
        }
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

/// A direction: `+x`, `-z`, `y`, or `[a, b, c]`, made unit.
fn direction(text: &str, v: &str) -> Result<Vector3> {
    let axis = |s: &str| match s {
        "x" => Some(Vector3::new(1.0, 0.0, 0.0)),
        "y" => Some(Vector3::new(0.0, 1.0, 0.0)),
        "z" => Some(Vector3::new(0.0, 0.0, 1.0)),
        _ => None,
    };
    let lower = v.to_ascii_lowercase();
    let (sign, rest) = match lower.strip_prefix('-') {
        Some(r) => (-1.0, r),
        None => (1.0, lower.strip_prefix('+').unwrap_or(&lower)),
    };
    if let Some(a) = axis(rest) {
        return Ok(a * sign);
    }
    let inner = v
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .ok_or_else(|| {
            bad(
                text,
                v,
                format!("{v} isn't a direction: +x, -z or [a, b, c]"),
            )
        })?;
    let parts: Vec<f64> = inner
        .split(',')
        .map(|s| s.trim().parse::<f64>())
        .collect::<std::result::Result<_, _>>()
        .map_err(|_| bad(text, v, format!("{v} isn't three numbers")))?;
    let [a, b, c] = parts[..] else {
        return Err(bad(text, v, format!("{v} isn't three numbers")));
    };
    Vector3::new(a, b, c)
        .normalize()
        .map(|u| u.get())
        .ok_or_else(|| bad(text, v, format!("{v} has no direction")))
}

impl Query {
    /// Parses `text`; `kind` is the inspect flag's, or `None` in a
    /// reference, where a `type` or the word `edge` or `face` says.
    /// Lengths are in `unit` unless they say, and may read the part's
    /// parameters (`z=t`).
    pub fn parse(text: &str, kind: Option<Kind>, unit: Unit, env: &Env) -> Result<Query> {
        let lookup = |n: &str| env.get(n);
        let length = |k: &str, v: &str| -> Result<f64> {
            Quantity::eval(v, unit, &lookup)
                .map(|q| q.meters())
                .map_err(|e| bad(text, &format!("{k}={v}"), format!("{k}={v}: {}", e.message)))
        };
        let mut q = Query {
            text: text.to_owned(),
            kind: Kind::Edge,
            ty: None,
            radius: None,
            length: None,
            normal: None,
            axis: None,
            parallel: None,
            at: [None; 3],
            feature: None,
            solid: None,
        };
        let mut said: Option<Kind> = kind;
        let mut say = |k: Kind, t: &str| -> Result<()> {
            match said {
                Some(s) if s != k => Err(bad(
                    text,
                    t,
                    format!("it asks for both a {} and an {}", s.as_str(), k.as_str()),
                )),
                _ => {
                    said = Some(k);
                    Ok(())
                }
            }
        };
        let all = terms(text);
        if all.is_empty() {
            return Err(bad(text, text, "it has no terms"));
        }
        for t in all {
            let Some((k, v)) = t.split_once('=') else {
                match t {
                    "edge" | "edges" => say(Kind::Edge, t)?,
                    "face" | "faces" => say(Kind::Face, t)?,
                    _ => return Err(bad(text, t, format!("{t} isn't a term"))),
                }
                continue;
            };
            match k {
                "type" => {
                    if EDGE_TYPES.contains(&v) {
                        say(Kind::Edge, t)?;
                    } else if FACE_TYPES.contains(&v) {
                        say(Kind::Face, t)?;
                    } else if !EITHER_TYPES.contains(&v) {
                        return Err(bad(text, t, format!("type {v} isn't one inspect reports")));
                    }
                    q.ty = Some(v.to_owned());
                }
                "radius" => q.radius = Some(length(k, v)?),
                "length" => {
                    say(Kind::Edge, t)?;
                    q.length = Some(length(k, v)?);
                }
                "normal" => {
                    say(Kind::Face, t)?;
                    q.normal = Some(direction(text, v)?);
                }
                "axis" => q.axis = Some(direction(text, v)?),
                "parallel" => q.parallel = Some(direction(text, v)?),
                "x" | "y" | "z" => {
                    let i = (k.as_bytes()[0] - b'x') as usize;
                    q.at[i] = Some(match v {
                        "min" => Coord::Min,
                        "max" => Coord::Max,
                        _ => Coord::At(length(k, v)?),
                    });
                }
                "feature" => q.feature = Some(Id::parse(v, "feature")?),
                "solid" => q.solid = Some(Id::parse(v, "solid")?),
                _ => return Err(bad(text, t, format!("{k} isn't a term"))),
            }
        }
        q.kind = said.ok_or_else(|| {
            bad(
                text,
                text,
                "it doesn't say edges or faces: add edge or face, or a type that says",
            )
        })?;
        Ok(q)
    }
}

#[cfg(test)]
mod parse_tests {
    use super::*;

    fn parse(t: &str, k: Option<Kind>) -> Result<Query> {
        Query::parse(t, k, Unit::Mm, &Env::empty())
    }

    #[test]
    fn terms_read_as_a_query() {
        assert_eq!(terms("a=[1, 2, 3], b=c  d"), ["a=[1, 2, 3]", "b=c", "d"]);
        let q = parse("type=circle radius=30mm, z=max", None).unwrap();
        assert_eq!(q.kind, Kind::Edge);
        assert_eq!(q.ty.as_deref(), Some("circle"));
        assert!((q.radius.unwrap() - 0.03).abs() < 1e-15);
        assert_eq!(q.at, [None, None, Some(Coord::Max)]);
        // A bare number is in the project's unit; a normal says faces.
        let q = parse("normal=-x x=12", None).unwrap();
        assert_eq!(q.kind, Kind::Face);
        assert_eq!(q.normal, Some(Vector3::new(-1.0, 0.0, 0.0)));
        let Some(Coord::At(x)) = q.at[0] else {
            panic!("{q:?}")
        };
        assert!((x - 0.012).abs() < 1e-15);
        // A vector is made unit; the caller's kind stands.
        let q = parse("parallel=[0, 0, 2]", Some(Kind::Edge)).unwrap();
        assert_eq!(q.parallel, Some(Vector3::new(0.0, 0.0, 1.0)));
        // What doesn't read names its term.
        for (t, term) in [
            ("parallel=z", "parallel=z"),
            ("type=bogus", "type=bogus"),
            ("colour=red", "colour=red"),
            ("type=circle normal=+z", "normal=+z"),
            ("edge z=tall", "z=tall"),
            ("face normal=[1,0]", "[1,0]"),
            ("", ""),
        ] {
            let e = parse(t, None).unwrap_err();
            assert_eq!(e.code, Code::QueryInvalid, "{t}: {e}");
            assert_eq!(e.details["term"], term, "{t}: {e}");
        }
    }
}

