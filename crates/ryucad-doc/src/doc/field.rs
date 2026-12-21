//! Field features (ryufield 1.B, design 1480): a tree of typed nodes, each
//! a JSON object with a `node` tag and named fields, every number a
//! quantity or expression checked for its dimension. `body` present
//! founds a field body sampled at its `resolution`; absent, the tree is a
//! field other `field` nodes reuse by ID. Pure data: ryucad turns it into
//! `ryufield::Node`, which this crate never sees.
//!
//! ```json
//! {"body": {"resolution": "0.2 mm"},
//!  "node": {"node": "intersect",
//!           "of": [{"node": "sheet", "thickness": "0.6 mm",
//!                   "of": {"node": "tpms", "kind": "gyroid", "cell": "8 mm"}},
//!                  {"node": "box", "size": ["40 mm", "40 mm", "20 mm"]}]}}
//! ```

use super::files::{Obj, Placement, invalid};
use crate::error::Result;
use crate::expr::Env;
use crate::units::{Field as Dim, Quantity, Unit};
use ryu_doc::id::Id;
use serde_json::{Value, json};

/// The feature format a field feature is written at (ryufield 1.B).
pub const FORMAT: u64 = 36;

/// The deepest tree a file may hold, as `ryufield::node::MAX_NODE_DEPTH`
/// (ryucad's tests check they agree): reading recurses.
pub const MAX_DEPTH: usize = 64;

/// The finest resolution a field body takes, in meters, as
/// `ryufield::octree::MIN_RESOLUTION` (ryucad's tests check they agree).
pub const MIN_RESOLUTION: f64 = 1e-6;

/// A distance node's mesh chord when it names none, in meters: ryucad's
/// export default (ryufield 1.C).
pub const DISTANCE_CHORD: f64 = 1e-5;

/// The finest chord a distance node takes: ten times ryukei's linear
/// resolution, as `MeshParams` requires.
pub const MIN_DISTANCE_CHORD: f64 = 1e-7;

/// Every node tag, in the order `feature types field` lists them.
pub const NODES: [&str; 15] = [
    "tpms",
    "sheet",
    "solid",
    "box",
    "ball",
    "cylinder",
    "half_space",
    "distance",
    "union",
    "intersect",
    "subtract",
    "blend",
    "offset",
    "shell",
    "field",
];

/// The fields each node takes, in the order `feature types field` lists
/// them (`node` itself left out).
pub fn node_fields(tag: &str) -> &'static [&'static str] {
    match tag {
        "tpms" => &["kind", "cell", "phase"],
        "sheet" => &["of", "thickness"],
        "solid" => &["of", "level"],
        "box" => &["size", "placement"],
        "ball" => &["radius", "placement"],
        "cylinder" => &["radius", "height", "placement"],
        "half_space" => &["placement"],
        "distance" => &["body", "faces", "side", "chord"],
        "union" | "intersect" => &["of"],
        "subtract" => &["from", "minus"],
        "blend" => &["op", "of", "radius"],
        "offset" => &["of", "by"],
        "shell" => &["of", "thickness", "side"],
        "field" => &["id"],
        _ => &[],
    }
}

/// A field feature: its tree, and the body it founds, if it founds one.
#[derive(Clone, Debug, PartialEq)]
pub struct FieldFeature {
    pub node: FieldNode,
    /// The resolution its body is sampled at; `None`: it founds nothing.
    pub resolution: Option<Quantity>,
}

/// A TPMS's kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TpmsKind {
    Gyroid,
    SchwarzP,
    Diamond,
}

impl TpmsKind {
    pub const ALL: [TpmsKind; 3] = [TpmsKind::Gyroid, TpmsKind::SchwarzP, TpmsKind::Diamond];

    pub fn as_str(self) -> &'static str {
        match self {
            TpmsKind::Gyroid => "gyroid",
            TpmsKind::SchwarzP => "schwarz_p",
            TpmsKind::Diamond => "diamond",
        }
    }
}

/// A blend's combination.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlendOp {
    Union,
    Intersect,
    Subtract,
}

impl BlendOp {
    pub const ALL: [BlendOp; 3] = [BlendOp::Union, BlendOp::Intersect, BlendOp::Subtract];

    pub fn as_str(self) -> &'static str {
        match self {
            BlendOp::Union => "union",
            BlendOp::Intersect => "intersect",
            BlendOp::Subtract => "subtract",
        }
    }
}

/// Which side of its field's boundary a shell's wall is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Inside,
    Outside,
}

/// A TPMS's cell: one length for all three axes, or one each.
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    One(Quantity),
    Three([Quantity; 3]),
}

/// A node, as its file has it: every quantity as written.
#[derive(Clone, Debug, PartialEq)]
pub enum FieldNode {
    Tpms {
        kind: TpmsKind,
        cell: Cell,
        phase: Option<[Quantity; 3]>,
    },
    Sheet {
        of: Box<FieldNode>,
        thickness: Quantity,
    },
    Solid {
        of: Box<FieldNode>,
        level: Option<Quantity>,
    },
    Box {
        size: [Quantity; 3],
        placement: Option<Placement>,
    },
    Ball {
        radius: Quantity,
        placement: Option<Placement>,
    },
    Cylinder {
        radius: Quantity,
        height: Quantity,
        placement: Option<Placement>,
    },
    HalfSpace {
        placement: Placement,
    },
    /// The distance to a body or to faces (ryufield 1.C): `signed`
    /// (negative inside) unless its side is `unsigned`.
    Distance {
        to: Measured,
        signed: bool,
        chord: Option<Quantity>,
    },
    Union(Vec<FieldNode>),
    Intersect(Vec<FieldNode>),
    Subtract {
        from: Box<FieldNode>,
        minus: Box<FieldNode>,
    },
    Blend {
        op: BlendOp,
        of: [Box<FieldNode>; 2],
        radius: Quantity,
    },
    Offset {
        of: Box<FieldNode>,
        by: Quantity,
    },
    Shell {
        of: Box<FieldNode>,
        thickness: Quantity,
        side: Side,
    },
    /// Another field feature's tree, by its ID.
    Field {
        id: Id,
    },
}

/// What a distance node measures to.
#[derive(Clone, Debug, PartialEq)]
pub enum Measured {
    /// A solid, by its founder, as the field feature sees it.
    Body(Id),
    /// Faces of one body.
    Faces(Vec<super::reference::Reference>),
}

impl FieldFeature {
    pub fn fields(&self) -> Value {
        let mut v = json!({"node": self.node.to_json()});
        if let Some(r) = &self.resolution {
            v["body"] = json!({"resolution": r.text()});
        }
        v
    }

    /// The field features its tree reuses, each once, in tree order.
    pub fn uses(&self) -> Vec<&Id> {
        let mut out = Vec::new();
        self.node.walk(&mut |n| {
            if let FieldNode::Field { id } = n
                && !out.contains(&id)
            {
                out.push(id);
            }
        });
        out
    }

    /// The solids its distance nodes measure to by `body`, each once, in
    /// tree order, with whether the distance is signed.
    pub fn bodies(&self) -> Vec<(&Id, bool)> {
        let mut out: Vec<(&Id, bool)> = Vec::new();
        self.node.walk(&mut |n| {
            if let FieldNode::Distance {
                to: Measured::Body(b),
                signed,
                ..
            } = n
                && !out.iter().any(|(x, _)| *x == b)
            {
                out.push((b, *signed));
            }
        });
        out
    }

    /// Its distance nodes' faces in tree order, each as `node.faces.<k>`.
    pub fn references(&self) -> Vec<(String, &super::reference::Reference)> {
        let mut out = Vec::new();
        self.node.walk(&mut |n| {
            if let FieldNode::Distance {
                to: Measured::Faces(f),
                ..
            } = n
            {
                for r in f {
                    out.push((format!("node.faces.{}", out.len()), r));
                }
            }
        });
        out
    }

    #[doc(hidden)]
    pub fn from_fields(o: &mut Obj, default: Unit, env: &Env) -> Result<FieldFeature> {
        let node = FieldNode::from_json(&o.take("node")?, "/node", 0, default, env)?;
        let resolution = match o.take_opt("body") {
            None => None,
            Some(b) => {
                let mut bo = Obj::new(&b, "/body")?;
                let r = length(&bo.take("resolution")?, "/body/resolution", default, env)?;
                bo.finish()?;
                if r.meters() < MIN_RESOLUTION {
                    return Err(invalid(
                        "/body/resolution",
                        &format!(
                            "a field body's resolution is at least 1 um (0.001 mm), not {}",
                            r.text()
                        ),
                    )
                    .with("reason", "resolution_too_fine"));
                }
                Some(r)
            }
        };
        Ok(FieldFeature { node, resolution })
    }
}

fn length(v: &Value, at: &str, default: Unit, env: &Env) -> Result<Quantity> {
    Quantity::from_json_as(v, Dim::Length(default), &|n| env.get(n))
        .map_err(|e| e.with("pointer", at))
}

/// A length greater than zero.
fn positive(v: &Value, at: &str, what: &str, default: Unit, env: &Env) -> Result<Quantity> {
    let q = length(v, at, default, env)?;
    if q.meters().is_nan() || q.meters() <= 0.0 {
        return Err(invalid(
            at,
            &format!("{what} is greater than zero, not {}", q.text()),
        )
        .with("reason", "not_positive"));
    }
    Ok(q)
}

fn three(
    v: &Value,
    at: &str,
    each: impl Fn(&Value, &str) -> Result<Quantity>,
) -> Result<[Quantity; 3]> {
    match v.as_array().map(Vec::as_slice) {
        Some([a, b, c]) => Ok([
            each(a, &format!("{at}/0"))?,
            each(b, &format!("{at}/1"))?,
            each(c, &format!("{at}/2"))?,
        ]),
        _ => Err(invalid(at, "expected three lengths")),
    }
}

fn word<T: Copy>(
    v: &Value,
    at: &str,
    what: &str,
    all: &[T],
    name: fn(T) -> &'static str,
) -> Result<T> {
    let s = v.as_str().unwrap_or_default();
    all.iter().copied().find(|t| name(*t) == s).ok_or_else(|| {
        let known: Vec<&str> = all.iter().map(|t| name(*t)).collect();
        invalid(at, &format!("{what} is one of {}", known.join(", ")))
            .with("reason", "unknown_word")
            .with("known", known)
    })
}

impl FieldNode {
    /// Every node of the tree, parents before children, in field order.
    pub fn walk<'a>(&'a self, f: &mut impl FnMut(&'a FieldNode)) {
        f(self);
        match self {
            FieldNode::Sheet { of, .. }
            | FieldNode::Solid { of, .. }
            | FieldNode::Offset { of, .. }
            | FieldNode::Shell { of, .. } => of.walk(f),
            FieldNode::Union(xs) | FieldNode::Intersect(xs) => xs.iter().for_each(|x| x.walk(f)),
            FieldNode::Subtract { from, minus } => {
                from.walk(f);
                minus.walk(f);
            }
            FieldNode::Blend { of, .. } => of.iter().for_each(|x| x.walk(f)),
            FieldNode::Tpms { .. }
            | FieldNode::Box { .. }
            | FieldNode::Ball { .. }
            | FieldNode::Cylinder { .. }
            | FieldNode::HalfSpace { .. }
            | FieldNode::Distance { .. }
            | FieldNode::Field { .. } => {}
        }
    }

    pub fn tag(&self) -> &'static str {
        match self {
            FieldNode::Tpms { .. } => "tpms",
            FieldNode::Sheet { .. } => "sheet",
            FieldNode::Solid { .. } => "solid",
            FieldNode::Box { .. } => "box",
            FieldNode::Ball { .. } => "ball",
            FieldNode::Cylinder { .. } => "cylinder",
            FieldNode::HalfSpace { .. } => "half_space",
            FieldNode::Distance { .. } => "distance",
            FieldNode::Union(_) => "union",
            FieldNode::Intersect(_) => "intersect",
            FieldNode::Subtract { .. } => "subtract",
            FieldNode::Blend { .. } => "blend",
            FieldNode::Offset { .. } => "offset",
            FieldNode::Shell { .. } => "shell",
            FieldNode::Field { .. } => "field",
        }
    }

    pub fn to_json(&self) -> Value {
        let q = |q: &Quantity| json!(q.text());
        let qs = |a: &[Quantity; 3]| json!(a.iter().map(Quantity::text).collect::<Vec<_>>());
        let mut v = match self {
            FieldNode::Tpms { kind, cell, phase } => {
                let mut v = json!({"kind": kind.as_str(), "cell": match cell {
                    Cell::One(c) => q(c),
                    Cell::Three(c) => qs(c),
                }});
                if let Some(p) = phase {
                    v["phase"] = qs(p);
                }
                v
            }
            FieldNode::Sheet { of, thickness } => {
                json!({"of": of.to_json(), "thickness": q(thickness)})
            }
            FieldNode::Solid { of, level } => {
                let mut v = json!({"of": of.to_json()});
                if let Some(l) = level {
                    v["level"] = q(l);
                }
                v
            }
            FieldNode::Box { size, placement } => {
                let mut v = json!({"size": qs(size)});
                if let Some(p) = placement {
                    v["placement"] = p.to_json();
                }
                v
            }
            FieldNode::Ball { radius, placement } => {
                let mut v = json!({"radius": q(radius)});
                if let Some(p) = placement {
                    v["placement"] = p.to_json();
                }
                v
            }
            FieldNode::Cylinder {
                radius,
                height,
                placement,
            } => {
                let mut v = json!({"radius": q(radius), "height": q(height)});
                if let Some(p) = placement {
                    v["placement"] = p.to_json();
                }
                v
            }
            FieldNode::HalfSpace { placement } => json!({"placement": placement.to_json()}),
            FieldNode::Distance { to, signed, chord } => {
                let mut v = match to {
                    Measured::Body(b) => json!({"body": b}),
                    Measured::Faces(f) => json!({"faces":
                        f.iter().map(super::reference::Reference::to_json).collect::<Vec<_>>()}),
                };
                if !signed {
                    v["side"] = json!("unsigned");
                }
                if let Some(c) = chord {
                    v["chord"] = q(c);
                }
                v
            }
            FieldNode::Union(xs) | FieldNode::Intersect(xs) => {
                json!({"of": xs.iter().map(FieldNode::to_json).collect::<Vec<_>>()})
            }
            FieldNode::Subtract { from, minus } => {
                json!({"from": from.to_json(), "minus": minus.to_json()})
            }
            FieldNode::Blend { op, of, radius } => json!({
                "op": op.as_str(),
                "of": [of[0].to_json(), of[1].to_json()],
                "radius": q(radius),
            }),
            FieldNode::Offset { of, by } => json!({"of": of.to_json(), "by": q(by)}),
            FieldNode::Shell {
                of,
                thickness,
                side,
            } => {
                let mut v = json!({"of": of.to_json(), "thickness": q(thickness)});
                if *side == Side::Outside {
                    v["side"] = json!("outside");
                }
                v
            }
            FieldNode::Field { id } => json!({"id": id}),
        };
        v["node"] = json!(self.tag());
        v
    }

    /// Reads the node at JSON pointer `at`, `depth` below the root.
    pub fn from_json(
        v: &Value,
        at: &str,
        depth: usize,
        default: Unit,
        env: &Env,
    ) -> Result<FieldNode> {
        if depth >= MAX_DEPTH {
            return Err(invalid(
                at,
                &format!(
                    "a field's tree is at most {MAX_DEPTH} nodes deep: reuse a field by its ID"
                ),
            )
            .with("reason", "too_deep"));
        }
        let mut o = Obj::new(v, at)?;
        let tag = o.take("node")?;
        let tag = tag.as_str().unwrap_or_default().to_owned();
        let p = |k: &str| format!("{at}/{k}");
        let child = |o: &mut Obj, k: &str| -> Result<Box<FieldNode>> {
            Ok(Box::new(FieldNode::from_json(
                &o.take(k)?,
                &p(k),
                depth + 1,
                default,
                env,
            )?))
        };
        let children = |o: &mut Obj, min: usize| -> Result<Vec<FieldNode>> {
            let of = o.take("of")?;
            let xs = of.as_array().filter(|a| a.len() >= min).ok_or_else(|| {
                invalid(&p("of"), &format!("of is a list of {min} or more nodes"))
            })?;
            xs.iter()
                .enumerate()
                .map(|(i, x)| {
                    FieldNode::from_json(x, &format!("{at}/of/{i}"), depth + 1, default, env)
                })
                .collect()
        };
        let placement = |o: &mut Obj| -> Result<Option<Placement>> {
            o.take_opt("placement")
                .map(|x| Placement::from_json(&x, default, &p("placement"), env))
                .transpose()
        };
        let n = match tag.as_str() {
            "tpms" => {
                let kind = word(
                    &o.take("kind")?,
                    &p("kind"),
                    "kind",
                    &TpmsKind::ALL,
                    TpmsKind::as_str,
                )?;
                let c = o.take("cell")?;
                let cell = if c.is_array() {
                    Cell::Three(three(&c, &p("cell"), |x, a| {
                        positive(x, a, "a cell", default, env)
                    })?)
                } else {
                    Cell::One(positive(&c, &p("cell"), "a cell", default, env)?)
                };
                let phase = o
                    .take_opt("phase")
                    .map(|x| three(&x, &p("phase"), |x, a| length(x, a, default, env)))
                    .transpose()?;
                FieldNode::Tpms { kind, cell, phase }
            }
            "sheet" => FieldNode::Sheet {
                of: child(&mut o, "of")?,
                thickness: positive(
                    &o.take("thickness")?,
                    &p("thickness"),
                    "a sheet's thickness",
                    default,
                    env,
                )?,
            },
            "solid" => FieldNode::Solid {
                of: child(&mut o, "of")?,
                level: o
                    .take_opt("level")
                    .map(|x| length(&x, &p("level"), default, env))
                    .transpose()?,
            },
            "box" => FieldNode::Box {
                size: three(&o.take("size")?, &p("size"), |x, a| {
                    positive(x, a, "a box's size", default, env)
                })?,
                placement: placement(&mut o)?,
            },
            "ball" => FieldNode::Ball {
                radius: positive(
                    &o.take("radius")?,
                    &p("radius"),
                    "a ball's radius",
                    default,
                    env,
                )?,
                placement: placement(&mut o)?,
            },
            "cylinder" => FieldNode::Cylinder {
                radius: positive(
                    &o.take("radius")?,
                    &p("radius"),
                    "a cylinder's radius",
                    default,
                    env,
                )?,
                height: positive(
                    &o.take("height")?,
                    &p("height"),
                    "a cylinder's height",
                    default,
                    env,
                )?,
                placement: placement(&mut o)?,
            },
            "half_space" => FieldNode::HalfSpace {
                placement: Placement::from_json(
                    &o.take("placement")?,
                    default,
                    &p("placement"),
                    env,
                )?,
            },
            "union" => FieldNode::Union(children(&mut o, 2)?),
            "intersect" => FieldNode::Intersect(children(&mut o, 2)?),
            "subtract" => FieldNode::Subtract {
                from: child(&mut o, "from")?,
                minus: child(&mut o, "minus")?,
            },
            "blend" => {
                let op = word(
                    &o.take("op")?,
                    &p("op"),
                    "op",
                    &BlendOp::ALL,
                    BlendOp::as_str,
                )?;
                let of = children(&mut o, 2)?;
                let [a, b]: [FieldNode; 2] = of
                    .try_into()
                    .map_err(|_| invalid(&p("of"), "a blend's of is two nodes"))?;
                FieldNode::Blend {
                    op,
                    of: [Box::new(a), Box::new(b)],
                    radius: positive(
                        &o.take("radius")?,
                        &p("radius"),
                        "a blend's radius",
                        default,
                        env,
                    )?,
                }
            }
            "offset" => FieldNode::Offset {
                of: child(&mut o, "of")?,
                by: length(&o.take("by")?, &p("by"), default, env)?,
            },
            "shell" => FieldNode::Shell {
                of: child(&mut o, "of")?,
                thickness: positive(
                    &o.take("thickness")?,
                    &p("thickness"),
                    "a shell's thickness",
                    default,
                    env,
                )?,
                side: match o.take_opt("side") {
                    None => Side::Inside,
                    Some(s) => match s.as_str() {
                        Some("inside") => Side::Inside,
                        Some("outside") => Side::Outside,
                        _ => {
                            return Err(invalid(&p("side"), "side is inside or outside")
                                .with("reason", "unknown_word")
                                .with("known", ["inside", "outside"]));
                        }
                    },
                },
            },
            "distance" => {
                let to = match (o.take_opt("body"), o.take_opt("faces")) {
                    (Some(b), None) => Measured::Body(
                        Id::parse(b.as_str().unwrap_or_default(), "feature")
                            .map_err(|e| e.with("pointer", p("body")))?,
                    ),
                    (None, Some(f)) => {
                        let xs = f.as_array().filter(|a| !a.is_empty()).ok_or_else(|| {
                            invalid(
                                &p("faces"),
                                "faces is a list of one or more face references",
                            )
                        })?;
                        Measured::Faces(
                            xs.iter()
                                .enumerate()
                                .map(|(i, x)| {
                                    super::reference::Reference::from_json(
                                        x,
                                        &format!("{at}/faces/{i}"),
                                    )
                                })
                                .collect::<Result<_>>()?,
                        )
                    }
                    _ => {
                        return Err(invalid(
                            &p("body"),
                            "a distance measures to one body or to faces: give body or faces",
                        )
                        .with("reason", "body_or_faces"));
                    }
                };
                let signed = match o.take_opt("side") {
                    None => true,
                    Some(s) => match s.as_str() {
                        Some("inside") => true,
                        Some("unsigned") => false,
                        _ => {
                            return Err(invalid(&p("side"), "side is inside or unsigned")
                                .with("reason", "unknown_word")
                                .with("known", ["inside", "unsigned"]));
                        }
                    },
                };
                if signed && matches!(to, Measured::Faces(_)) {
                    return Err(invalid(
                        &p("side"),
                        "faces have no inside: a distance to faces is \"side\": \"unsigned\"",
                    )
                    .with("reason", "faces_unsigned"));
                }
                let chord = o
                    .take_opt("chord")
                    .map(|x| positive(&x, &p("chord"), "a distance's chord", default, env))
                    .transpose()?;
                if let Some(c) = &chord
                    && c.meters() < MIN_DISTANCE_CHORD
                {
                    return Err(invalid(
                        &p("chord"),
                        &format!("a distance's chord is at least 0.0001 mm, not {}", c.text()),
                    )
                    .with("reason", "chord_too_fine"));
                }
                FieldNode::Distance { to, signed, chord }
            }
            "field" => {
                let id = o.take("id")?;
                let id = Id::parse(id.as_str().unwrap_or_default(), "feature")
                    .map_err(|e| e.with("pointer", p("id")))?;
                FieldNode::Field { id }
            }
            _ => {
                return Err(
                    invalid(&p("node"), &format!("node is one of {}", NODES.join(", ")))
                        .with("reason", "unknown_node")
                        .with("known", NODES),
                );
            }
        };
        o.finish()?;
        Ok(n)
    }
}

/// The expression strings of a node tree, for parameter renames and
/// dependencies (`files::expression_strings`): every quantity's text.
pub fn expression_strings(v: &mut Value) -> Vec<&mut String> {
    let mut out = Vec::new();
    collect(v, &mut out);
    out
}

fn collect<'a>(v: &'a mut Value, out: &mut Vec<&'a mut String>) {
    let Some(o) = v.as_object_mut() else { return };
    for (k, x) in o.iter_mut() {
        match (k.as_str(), x) {
            // Words, not quantities.
            ("node" | "kind" | "op" | "side" | "id" | "body" | "faces", _) => {}
            ("of" | "from" | "minus", Value::Array(xs)) => {
                xs.iter_mut().for_each(|x| collect(x, out))
            }
            ("of" | "from" | "minus", x @ Value::Object(_)) => collect(x, out),
            ("placement", Value::Object(p)) => {
                if let Some(Value::Array(a)) = p.get_mut("origin") {
                    out.extend(a.iter_mut().filter_map(|x| match x {
                        Value::String(s) => Some(s),
                        _ => None,
                    }));
                }
            }
            (_, Value::String(s)) => out.push(s),
            (_, Value::Array(a)) => out.extend(a.iter_mut().filter_map(|x| match x {
                Value::String(s) => Some(s),
                _ => None,
            })),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Code;

    #[test]
    fn a_distance_reads_and_writes_a_body_or_faces() {
        let body = json!({"node": "distance", "body": "bracket"});
        let n = FieldNode::from_json(&body, "/node", 0, Unit::Mm, &Env::default()).unwrap();
        assert_eq!(n.to_json(), body);
        let name = "0123456789abcdef0123456789abcdef";
        let faces = json!({"node": "distance", "faces": [{"feature": "bracket", "name": name}],
            "side": "unsigned", "chord": "0.02 mm"});
        let n = FieldNode::from_json(&faces, "/node", 0, Unit::Mm, &Env::default()).unwrap();
        assert_eq!(n.to_json(), faces);
        let f = read(json!({"node": {"node": "subtract",
            "from": {"node": "distance", "body": "bracket"},
            "minus": faces}}))
        .unwrap();
        assert_eq!(
            f.bodies(),
            [(&Id::parse("bracket", "feature").unwrap(), true)]
        );
        let refs = f.references();
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].0, "node.faces.0");
        assert_eq!(refs[0].1.feature.as_str(), "bracket");
    }

    #[test]
    fn a_distance_is_refused_at_its_pointer() {
        let refused = |v: Value| {
            let e = FieldNode::from_json(&v, "/node", 0, Unit::Mm, &Env::default()).unwrap_err();
            (e.details["pointer"].clone(), e.details["reason"].clone())
        };
        assert_eq!(
            refused(json!({"node": "distance"})),
            (json!("/node/body"), json!("body_or_faces"))
        );
        let name = "0123456789abcdef0123456789abcdef";
        assert_eq!(
            refused(json!({"node": "distance", "body": "b",
                "faces": [{"feature": "b", "name": name}]})),
            (json!("/node/body"), json!("body_or_faces"))
        );
        assert_eq!(
            refused(json!({"node": "distance", "faces": [{"feature": "b", "name": name}]})),
            (json!("/node/side"), json!("faces_unsigned"))
        );
        assert_eq!(
            refused(json!({"node": "distance", "body": "b", "chord": "0.00001 mm"})),
            (json!("/node/chord"), json!("chord_too_fine"))
        );
        assert_eq!(
            refused(json!({"node": "distance", "body": "b", "side": "outside"})),
            (json!("/node/side"), json!("unknown_word"))
        );
    }

    #[test]
    fn a_distances_chord_is_a_quantity_and_its_body_a_word() {
        let mut v = json!({"node": "distance", "body": "bracket", "chord": "c"});
        let got: Vec<String> = expression_strings(&mut v)
            .into_iter()
            .map(|s| s.clone())
            .collect();
        assert_eq!(got, ["c"]);
    }

    fn read(v: Value) -> Result<FieldFeature> {
        let mut o = Obj::new(&v, "")?;
        let f = FieldFeature::from_fields(&mut o, Unit::Mm, &Env::default())?;
        o.finish()?;
        Ok(f)
    }

    fn gyroid_block() -> Value {
        json!({
            "body": {"resolution": "0.2 mm"},
            "node": {"node": "intersect", "of": [
                {"node": "sheet", "thickness": "0.6 mm",
                 "of": {"node": "tpms", "kind": "gyroid", "cell": "8 mm"}},
                {"node": "box", "size": ["40 mm", "40 mm", "20 mm"]},
            ]},
        })
    }

    #[test]
    fn a_gyroid_block_reads_and_writes_back() {
        let f = read(gyroid_block()).unwrap();
        assert_eq!(f.resolution.as_ref().unwrap().meters(), 0.2e-3);
        assert_eq!(f.fields(), gyroid_block());
        let FieldNode::Intersect(of) = &f.node else {
            panic!("an intersect")
        };
        assert_eq!(of[0].tag(), "sheet");
        assert_eq!(of[1].tag(), "box");
    }

    #[test]
    fn every_node_reads_and_writes_back() {
        let p = json!({"origin": ["0 mm", "0 mm", "1 mm"], "x": [1, 0, 0], "z": [0, 0, 1]});
        let leaf = json!({"node": "ball", "radius": "5 mm"});
        for v in [
            json!({"node": "tpms", "kind": "diamond", "cell": ["4 mm", "4 mm", "6 mm"], "phase": ["0 mm", "1 mm", "-1 mm"]}),
            json!({"node": "sheet", "of": leaf, "thickness": "1 mm"}),
            json!({"node": "solid", "of": leaf, "level": "-0.5 mm"}),
            json!({"node": "box", "size": ["1 mm", "2 mm", "3 mm"], "placement": p}),
            json!({"node": "ball", "radius": "5 mm", "placement": p}),
            json!({"node": "cylinder", "radius": "2 mm", "height": "8 mm"}),
            json!({"node": "half_space", "placement": p}),
            json!({"node": "union", "of": [leaf, leaf, leaf]}),
            json!({"node": "intersect", "of": [leaf, leaf]}),
            json!({"node": "subtract", "from": leaf, "minus": leaf}),
            json!({"node": "blend", "op": "subtract", "of": [leaf, leaf], "radius": "1 mm"}),
            json!({"node": "offset", "of": leaf, "by": "-0.6 mm"}),
            json!({"node": "shell", "of": leaf, "thickness": "1.2 mm", "side": "outside"}),
            json!({"node": "shell", "of": leaf, "thickness": "1.2 mm"}),
            json!({"node": "field", "id": "gyroid"}),
        ] {
            let f = read(json!({"node": v})).unwrap();
            assert_eq!(f.fields(), json!({"node": v}), "{v}");
            assert!(f.resolution.is_none());
        }
        // Every tag the reader takes is listed, with its fields.
        for t in NODES {
            assert!(!node_fields(t).is_empty(), "{t}");
        }
    }

    #[test]
    fn refusals_name_their_pointer() {
        let cases = [
            (
                json!({"node": {"node": "lattice"}}),
                "/node/node",
                Some("unknown_node"),
            ),
            (
                json!({"node": {"node": "union", "of": [{"node": "ball", "radius": "1"}, {"node": "ball"}]}}),
                "/node/of/1/radius",
                None,
            ),
            (
                json!({"node": {"node": "sheet", "thickness": "0", "of": {"node": "ball", "radius": "1"}}}),
                "/node/thickness",
                Some("not_positive"),
            ),
            (
                json!({"node": {"node": "tpms", "kind": "lidinoid", "cell": "8"}}),
                "/node/kind",
                Some("unknown_word"),
            ),
            (
                json!({"node": {"node": "union", "of": [{"node": "ball", "radius": "1"}]}}),
                "/node/of",
                None,
            ),
            (
                json!({"node": {"node": "ball", "radius": "1", "colour": "red"}}),
                "/node/colour",
                None,
            ),
            (
                json!({"node": {"node": "ball", "radius": "1"}, "body": {"resolution": "0.0001 mm"}}),
                "/body/resolution",
                Some("resolution_too_fine"),
            ),
        ];
        for (v, at, reason) in cases {
            let e = read(v.clone()).unwrap_err();
            assert_eq!(e.details["pointer"], json!(at), "{v}: {e:?}");
            if let Some(r) = reason {
                assert_eq!(e.details["reason"], json!(r), "{v}");
            }
        }
        // A wrong dimension is refused as a quantity.
        let e = read(json!({"node": {"node": "ball", "radius": "30 deg"}})).unwrap_err();
        assert_eq!(e.details["pointer"], json!("/node/radius"));
        assert_ne!(e.code, Code::Internal);
    }

    #[test]
    fn a_tree_too_deep_is_refused_where_it_passes_the_limit() {
        let mut v = json!({"node": "ball", "radius": "1"});
        for _ in 0..MAX_DEPTH {
            v = json!({"node": "offset", "of": v, "by": "0"});
        }
        let e = read(json!({"node": v})).unwrap_err();
        assert_eq!(e.details["reason"], json!("too_deep"));
    }

    #[test]
    fn uses_lists_each_reused_field_once() {
        let f = read(json!({"node": {"node": "subtract",
            "from": {"node": "field", "id": "infill"},
            "minus": {"node": "union", "of": [{"node": "field", "id": "keepouts"},
                                               {"node": "field", "id": "infill"}]}}}))
        .unwrap();
        let uses: Vec<&str> = f.uses().into_iter().map(Id::as_str).collect();
        assert_eq!(uses, ["infill", "keepouts"]);
    }

    #[test]
    fn expression_strings_are_every_quantity_but_no_word() {
        let mut v = json!({"node": "intersect", "of": [
            {"node": "sheet", "thickness": "wall", "of": {"node": "tpms", "kind": "gyroid", "cell": ["c", "c", "2 * c"]}},
            {"node": "box", "size": ["w", "w", "h"], "placement": {"origin": ["x0", "0", "0"], "x": [1, 0, 0], "z": [0, 0, 1]}},
            {"node": "field", "id": "keepouts"},
        ]});
        let mut found: Vec<String> = expression_strings(&mut v)
            .into_iter()
            .map(|s| s.clone())
            .collect();
        found.sort();
        assert_eq!(
            found,
            ["0", "0", "2 * c", "c", "c", "h", "w", "w", "wall", "x0"]
        );
    }
}
