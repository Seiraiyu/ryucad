//! What a board document's annotations name on the board (design 1357):
//! `outline` and its edges, cutouts and theirs, holes, vias, pads,
//! parts' origins and datums. Indexes count from 1. An envelope's cutout
//! is named by its MCAD item as well as by its index.

use super::Key;
use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Ref {
    Outline,
    /// The outline's `k`th edge, from its start.
    Edge(usize),
    /// A cutout by `c<k>` or its envelope item.
    Cutout(String),
    /// A cutout's `k`th edge.
    CutoutEdge(String, usize),
    Hole(String),
    Via(String),
    Pad(String, String),
    Part(String),
    Datum(Key),
}

fn index(t: &str, letter: char) -> Option<usize> {
    let n = t.strip_prefix(letter)?;
    if n.is_empty() || n.starts_with('0') || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    n.parse().ok()
}

fn word(t: &str) -> Option<String> {
    (!t.is_empty() && !t.contains('/')).then(|| t.to_owned())
}

impl Ref {
    pub fn parse(text: &str) -> Option<Ref> {
        let parts: Vec<&str> = text.split('/').collect();
        match parts.as_slice() {
            ["outline"] => Some(Ref::Outline),
            ["outline", e] => index(e, 'e').map(Ref::Edge),
            ["cutout", c] => word(c).map(Ref::Cutout),
            ["cutout", c, e] => Some(Ref::CutoutEdge(word(c)?, index(e, 'e')?)),
            ["hole", h] => word(h).map(Ref::Hole),
            ["via", v] => word(v).map(Ref::Via),
            ["pad", p, n] => Some(Ref::Pad(word(p)?, word(n)?)),
            ["part", p] => word(p).map(Ref::Part),
            ["datum", g] => Key::parse(g, "g").map(Ref::Datum),
            _ => None,
        }
    }

    /// The kind's word, as candidates are grouped.
    pub fn kind(&self) -> &'static str {
        match self {
            Ref::Outline | Ref::Edge(_) => "outline",
            Ref::Cutout(_) | Ref::CutoutEdge(..) => "cutout",
            Ref::Hole(_) => "hole",
            Ref::Via(_) => "via",
            Ref::Pad(..) => "pad",
            Ref::Part(_) => "part",
            Ref::Datum(_) => "datum",
        }
    }
}

impl fmt::Display for Ref {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Ref::Outline => write!(f, "outline"),
            Ref::Edge(k) => write!(f, "outline/e{k}"),
            Ref::Cutout(c) => write!(f, "cutout/{c}"),
            Ref::CutoutEdge(c, k) => write!(f, "cutout/{c}/e{k}"),
            Ref::Hole(h) => write!(f, "hole/{h}"),
            Ref::Via(v) => write!(f, "via/{v}"),
            Ref::Pad(p, n) => write!(f, "pad/{p}/{n}"),
            Ref::Part(p) => write!(f, "part/{p}"),
            Ref::Datum(g) => write!(f, "datum/{g}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_form_parses_and_writes_back() {
        for text in [
            "outline",
            "outline/e3",
            "cutout/c2",
            "cutout/env-hole-1",
            "cutout/c1/e4",
            "hole/h1",
            "via/v7",
            "pad/U1/14",
            "part/R3",
            "datum/g1",
        ] {
            let r = Ref::parse(text).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(r.to_string(), text);
        }
        for bad in [
            "",
            "outline/e0",
            "outline/x",
            "cutout/",
            "pad/U1",
            "datum/d1",
            "net/gnd",
        ] {
            assert!(Ref::parse(bad).is_none(), "{bad}");
        }
    }
}
