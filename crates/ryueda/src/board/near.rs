//! Spatial queries (ryueda 17.A, design 1358): what lies within a
//! distance of a point or a reference (`board near`), and the overlaps an
//! agent would otherwise compute itself (`board overlaps`). Pure functions
//! over a board's kept check; distances exact, an uncertain one counted as
//! within.

use super::connect::Connectivity;
use super::layout::Key;
use super::measure::{Target, full, target};
use super::shapes::BoardShapes;
use crate::error::{Code, Error, Result};
use ryu_board::geom::{Nm, Point};
use ryu_copper::measure::{self, Body};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// The farthest `board near` reaches: 50 mm.
pub const NEAR_MAX_NM: Nm = 50_000_000;
/// The most items one answer lists; the rest are counted.
pub const NEAR_MAX_ITEMS: usize = 500;

/// Where a query starts.
#[derive(Clone, Debug)]
pub enum From {
    Point(Point),
    /// A reference as `board measure` takes it (`R1/1`, `track/t1`,
    /// `via/v1`, `hole/h1`, `R1/1#hole`, `R1`, `net:NAME`).
    Ref(String),
    /// Several references' copper together (stage 19's `within` term).
    Refs(Vec<String>),
}

/// What a query keeps: every kind, layer and net when a set is empty.
#[derive(Clone, Debug, Default)]
pub struct Filter {
    pub kinds: BTreeSet<String>,
    /// Layer names as `board show` gives them (`top`, `in1`, `bottom`),
    /// or whole (`copper.top`, `silk.bottom`, `courtyard.top`).
    pub layers: BTreeSet<String>,
    pub nets: BTreeSet<String>,
}

/// The kinds `--kind` takes.
pub const KINDS: &[&str] = &[
    "pad",
    "track",
    "via",
    "pour",
    "graphic",
    "hole",
    "courtyard",
    "designator",
    "silk",
    "keepout",
    "mask",
];

impl Filter {
    fn kind(&self, k: &str) -> bool {
        self.kinds.is_empty() || self.kinds.contains(k)
    }

    fn layer(&self, name: Option<&str>) -> bool {
        if self.layers.is_empty() {
            return true;
        }
        let Some(n) = name else {
            return false;
        };
        let short = n.rsplit('.').next().unwrap_or(n);
        self.layers
            .iter()
            .any(|l| l == n || (n.starts_with("copper.") && l == short))
    }

    fn net(&self, net: Option<&str>) -> bool {
        self.nets.is_empty() || net.is_some_and(|n| self.nets.contains(n))
    }
}

/// One item within reach.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Near {
    pub reference: String,
    pub kind: &'static str,
    pub layer: Option<String>,
    pub net: Option<String>,
    pub distance_nm: Nm,
    pub exact: bool,
    pub bound_nm: Nm,
    /// The nearest point on the query's side, then on the item.
    pub at: [Point; 2],
}

impl Near {
    pub fn to_json(&self) -> Value {
        let mut v = json!({
            "reference": self.reference,
            "kind": self.kind,
            "distance_nm": self.distance_nm,
            "exact": self.exact,
            "bound_nm": self.bound_nm,
            "at": [[self.at[0].x, self.at[0].y], [self.at[1].x, self.at[1].y]],
        });
        if let Some(l) = &self.layer {
            v["layer"] = json!(l);
        }
        if let Some(n) = &self.net {
            v["net"] = json!(n);
        }
        v
    }
}

/// The query's own bodies by copper layer, every body it has, and what
/// to leave out of the answer.
struct Source {
    by_layer: BTreeMap<usize, Vec<Body>>,
    all: Vec<Body>,
    own_keys: BTreeSet<Key>,
    own_refs: BTreeSet<String>,
}

fn source(c: &Connectivity, s: &BoardShapes, from: &From) -> Result<Source> {
    let n = c.built.layers.len().max(1);
    let mut src = Source {
        by_layer: BTreeMap::new(),
        all: Vec::new(),
        own_keys: BTreeSet::new(),
        own_refs: BTreeSet::new(),
    };
    let refs: Vec<&str> = match from {
        From::Point(p) => {
            let b = Body::point(*p);
            for l in 0..n {
                src.by_layer.entry(l).or_default().push(b.clone());
            }
            src.all.push(b);
            return Ok(src);
        }
        From::Ref(r) => vec![r.as_str()],
        From::Refs(rs) => rs.iter().map(String::as_str).collect(),
    };
    for r in refs {
        src.own_refs.insert(full(&c.built.board, r));
        match target(c, s, r)? {
            Target::Copper(by, _) => {
                for (l, pieces) in by {
                    for (b, k) in pieces {
                        if let Some((k, _)) = k {
                            src.own_keys.insert(k);
                        }
                        src.by_layer.entry(l).or_default().push(b.clone());
                        src.all.push(b);
                    }
                }
            }
            Target::Plane(b) => {
                for l in 0..n {
                    src.by_layer.entry(l).or_default().push(b.clone());
                }
                src.all.push(b);
            }
        }
    }
    Ok(src)
}

/// The kind a copper key is.
fn copper_kind(k: &Key) -> &'static str {
    match k {
        Key::Pad { .. } | Key::PadDrill { .. } => "pad",
        Key::Track(_) => "track",
        Key::Via(..) | Key::ViaDrill(_) => "via",
        Key::Pour { .. } => "pour",
        Key::Graphic { .. } => "graphic",
        Key::Hole(_) => "hole",
    }
}

type Found = BTreeMap<(String, Option<String>), Near>;

/// Keeps the nearer of two findings of one (reference, layer).
fn keep(out: &mut Found, n: Near) {
    let key = (n.reference.clone(), n.layer.clone());
    match out.get(&key) {
        Some(old) if old.distance_nm <= n.distance_nm => {}
        _ => {
            out.insert(key, n);
        }
    }
}

/// Everything within `d` of `from` that `f` keeps, nearest first, then
/// by reference and layer.
pub fn within(
    c: &Connectivity,
    s: &BoardShapes,
    from: &From,
    d: Nm,
    f: &Filter,
) -> Result<Vec<Near>> {
    if !(0..=NEAR_MAX_NM).contains(&d) {
        return Err(Error::new(
            Code::InvalidParam,
            format!("--within is 0 to {} mm", NEAR_MAX_NM / 1_000_000),
        )
        .with("param", "within"));
    }
    for k in &f.kinds {
        if !KINDS.contains(&k.as_str()) {
            return Err(Error::new(
                Code::InvalidParam,
                format!("--kind is one of {}, not {k}", KINDS.join(", ")),
            )
            .with("param", "kind"));
        }
    }
    let src = source(c, s, from)?;
    let mut out = Found::new();
    copper_near(c, &src, d, f, &mut out);
    plane_near(c, s, &src, d, f, &mut out);
    let mut v: Vec<Near> = out.into_values().collect();
    v.sort_by(|a, b| {
        (a.distance_nm, &a.reference, &a.layer).cmp(&(b.distance_nm, &b.reference, &b.layer))
    });
    Ok(v)
}

fn copper_near(c: &Connectivity, src: &Source, d: Nm, f: &Filter, out: &mut Found) {
    let index = c.copper.bodies();
    for (&l, bodies) in &src.by_layer {
        let lname = c.built.layer_name(l).to_owned();
        if !f.layer(Some(&lname)) {
            continue;
        }
        for b in bodies {
            for hit in index.near_body(l, b, d) {
                let k = hit.key;
                if src.own_keys.contains(&k) {
                    continue;
                }
                let kind = copper_kind(&k);
                let reference = c.built.reference(&k);
                let net = c.built.layout.items.get(&k).and_then(|i| i.net.clone());
                if !f.kind(kind) || !f.net(net.as_deref()) || src.own_refs.contains(&reference) {
                    continue;
                }
                let Some(body) = index.body(&k) else {
                    continue;
                };
                let Some(x) = measure::distance(b, body) else {
                    continue;
                };
                keep(
                    out,
                    Near {
                        reference,
                        kind,
                        layer: Some(lname.clone()),
                        net,
                        distance_nm: x.nm,
                        exact: x.exact,
                        bound_nm: x.bound,
                        at: [x.a, x.b],
                    },
                );
            }
        }
    }
}

fn plane_near(
    _c: &Connectivity,
    _s: &BoardShapes,
    _src: &Source,
    _d: Nm,
    _f: &Filter,
    _out: &mut Found,
) {
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::file::CopperLayer;
    use crate::board::testing::{MM, UM, board};

    fn checked(
        s: crate::board::shapes::BoardShapes,
    ) -> (
        crate::board::connect::Connectivity,
        crate::board::shapes::BoardShapes,
    ) {
        let c = crate::board::connect::connect("b", &s);
        (c, s)
    }

    #[test]
    fn copper_near_a_point_by_exact_distance() {
        let mut s = board(20 * MM, 10 * MM);
        s.track("t1", "a", CopperLayer::Top, 250 * UM, &[(2 * MM, 2 * MM), (18 * MM, 2 * MM)])
            .track("t2", "b", CopperLayer::Top, 250 * UM, &[(2 * MM, 4 * MM), (18 * MM, 4 * MM)])
            .track("t3", "c", CopperLayer::Bottom, 250 * UM, &[(2 * MM, 3 * MM), (18 * MM, 3 * MM)]);
        let (c, s) = checked(s);
        let at = From::Point(Point::new(10 * MM, 3 * MM));
        let got = within(&c, &s, &at, MM, &Filter::default()).unwrap();
        let refs: Vec<(&str, i64)> = got
            .iter()
            .map(|n| (n.reference.as_str(), n.distance_nm))
            .collect();
        // The bottom track passes under the point.
        assert_eq!(
            refs,
            vec![("b:track/t3", 0), ("b:track/t1", 875 * UM), ("b:track/t2", 875 * UM)]
        );
        assert!(got.iter().all(|n| n.exact));
        assert_eq!(got[0].layer.as_deref(), Some("copper.bottom"));
        // A layer asked keeps that layer's copper only.
        let top = Filter {
            layers: ["top".to_owned()].into(),
            ..Filter::default()
        };
        assert_eq!(within(&c, &s, &at, MM, &top).unwrap().len(), 2);
        // A net asked keeps its copper only.
        let a = Filter {
            nets: ["a".to_owned()].into(),
            ..Filter::default()
        };
        assert_eq!(within(&c, &s, &at, MM, &a).unwrap().len(), 1);
    }

    #[test]
    fn copper_near_a_reference_leaves_the_reference_out_and_keeps_its_layers() {
        let mut s = board(20 * MM, 10 * MM);
        s.track("t1", "a", CopperLayer::Top, 250 * UM, &[(2 * MM, 2 * MM), (18 * MM, 2 * MM)])
            .track("t2", "b", CopperLayer::Top, 250 * UM, &[(2 * MM, 3 * MM), (18 * MM, 3 * MM)])
            .track("t3", "c", CopperLayer::Bottom, 250 * UM, &[(2 * MM, 2 * MM), (18 * MM, 2 * MM)]);
        let (c, s) = checked(s);
        let got = within(&c, &s, &From::Ref("track/t1".into()), MM, &Filter::default()).unwrap();
        assert_eq!(
            got.iter().map(|n| n.reference.as_str()).collect::<Vec<_>>(),
            vec!["b:track/t2"]
        );
        assert_eq!(got[0].distance_nm, 750 * UM);
    }

    #[test]
    fn a_reach_past_the_cap_or_below_zero_is_refused() {
        let (c, s) = checked(board(20 * MM, 10 * MM));
        let p = From::Point(Point::new(MM, MM));
        assert_eq!(
            within(&c, &s, &p, -1, &Filter::default()).unwrap_err().code,
            Code::InvalidParam
        );
        assert_eq!(
            within(&c, &s, &p, NEAR_MAX_NM + 1, &Filter::default())
                .unwrap_err()
                .code,
            Code::InvalidParam
        );
    }
}
