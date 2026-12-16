//! `measure`'s auto rules (design 1087): what one or two picks measure by
//! default, named in the answer's `rule`, and the headline values they add.

use super::pick::Resolved;
use super::{Kind, point, value};
use crate::error::{Code, Error, Result};
use crate::units::Unit;
use ryukei::geom::Point3;
use ryukei::measure::{self as kernel, EdgeShape, FaceShape, Properties, Value as Measured};
use serde_json::{Value, json};

/// Whether `kind` is measured in closed form as a datum is: a datum, a
/// coordinate system or a sketch point (ryucad 46.C).
fn closed_form(kind: &str) -> bool {
    kind.starts_with("datum") || matches!(kind, "coordinate system" | "sketch point")
}

/// Whether `legacy` answered as a hole, a path or a datum (one, two, or a
/// datum and an entity): no picks to resolve, its own rule.
pub fn own(v: &Value) -> bool {
    let special = |k: &Value| {
        k.as_str()
            .is_some_and(|k| matches!(k, "hole" | "path" | "helix") || closed_form(k))
    };
    special(&v["kind"])
        || v["kinds"]
            .as_array()
            .is_some_and(|ks| ks.iter().any(special))
}

/// The rule for one or two plain references `legacy` answered, and its
/// headline values.
pub fn annotate(v: &mut Value, picks: &[Resolved], unit: Unit) {
    if own(v) {
        let k = v["kind"].as_str().unwrap_or("datum").to_owned();
        v["rule"] = json!(if closed_form(&k) { "datum" } else { k.as_str() });
        return;
    }
    let one = |r: &Resolved| match r.sides.as_slice() {
        [s] => kernel::properties(s.holder.body(), s.entity)
            .ok()
            .map(|p| (s.clone(), p)),
        _ => None,
    };
    v["rule"] = json!(match picks {
        [a] => match one(a) {
            Some((
                s,
                Properties::Edge {
                    shape: EdgeShape::Arc { centre, radius, .. },
                    ..
                },
            )) => {
                v["radius"] = value(Measured::Exact(radius), Kind::Length, unit);
                v["diameter"] = value(Measured::Exact(2.0 * radius), Kind::Length, unit);
                v["centre"] = point(s.pose.apply_point(centre), unit);
                "circle"
            }
            Some((
                _,
                Properties::Face {
                    shape: FaceShape::Cylinder { radius, .. },
                    ..
                },
            )) => {
                v["radius"] = value(Measured::Exact(radius), Kind::Length, unit);
                v["diameter"] = value(Measured::Exact(2.0 * radius), Kind::Length, unit);
                "cylinder"
            }
            Some((
                _,
                Properties::Edge {
                    shape: EdgeShape::Line { .. },
                    ..
                },
            )) => "line",
            Some((_, Properties::Face { .. })) => "face",
            Some((_, Properties::Vertex { .. })) => "point",
            _ => "body",
        },
        [a, b] => two(v, a, b, unit),
        _ => "min",
    });
}

/// Two plain references' rule: centres where `legacy` found them, parallel
/// planar faces' normal distance, two vertices, two straight edges, else
/// the minimum.
fn two(v: &mut Value, a: &Resolved, b: &Resolved, unit: Unit) -> &'static str {
    if v.get("centres").is_some() {
        return "centres";
    }
    let one = |r: &Resolved| match r.sides.as_slice() {
        [s] => kernel::properties(s.holder.body(), s.entity)
            .ok()
            .map(|p| (s.clone(), p)),
        _ => None,
    };
    match (one(a), one(b)) {
        (
            Some((
                sa,
                Properties::Face {
                    shape:
                        FaceShape::Plane {
                            origin: oa,
                            normal: na,
                        },
                    ..
                },
            )),
            Some((
                sb,
                Properties::Face {
                    shape: FaceShape::Plane { origin: ob, .. },
                    ..
                },
            )),
        ) if parallel(&sa, &sb) => {
            let n = sa.pose.apply_unit(na).get();
            let gap = (sb.pose.apply_point(ob) - sa.pose.apply_point(oa))
                .dot(n)
                .abs();
            v["normal_distance"] = value(Measured::Exact(gap), Kind::Length, unit);
            "parallel_planes"
        }
        (Some((_, Properties::Vertex { .. })), Some((_, Properties::Vertex { .. }))) => "points",
        (
            Some((
                _,
                Properties::Edge {
                    shape: EdgeShape::Line { .. },
                    ..
                },
            )),
            Some((
                _,
                Properties::Edge {
                    shape: EdgeShape::Line { .. },
                    ..
                },
            )),
        ) => "lines",
        _ => "min",
    }
}

/// Whether two planar faces' planes are parallel (by `ANGULAR_RESOLUTION`).
fn parallel(a: &super::pick::Side, b: &super::pick::Side) -> bool {
    let n = |s: &super::pick::Side| match kernel::properties(s.holder.body(), s.entity) {
        Ok(Properties::Face {
            shape: FaceShape::Plane { normal, .. },
            ..
        }) => Some(s.pose.apply_unit(normal).get()),
        _ => None,
    };
    matches!((n(a), n(b)), (Some(x), Some(y)) if x.cross(y).length() <= ryukei::tol::ANGULAR_RESOLUTION)
}

/// Picks among which some is a point: two points' distance, a point and an
/// entity's least distance, three or more points' chain and its sum.
pub fn points(picks: &[Resolved], unit: Unit, preview: bool) -> Result<Value> {
    let exact = |p: Point3, q: Point3| value(Measured::Exact(p.distance(q)), Kind::Length, unit);
    match picks {
        [a] => {
            let p = a.point.ok_or_else(|| {
                Error::new(
                    Code::InvalidParam,
                    "pick a point, or measure the entity in auto mode",
                )
            })?;
            Ok(json!({"rule": "point", "point": point(p, unit)}))
        }
        [a, b] => match (a.point, b.point) {
            (Some(p), Some(q)) => Ok(json!({"rule": "points", "distance": exact(p, q),
                                            "points": [point(p, unit), point(q, unit)]})),
            _ => {
                let d = super::modes::least(&a.sides, &b.sides, preview)?;
                Ok(
                    json!({"rule": "min", "distance": value(d.distance, Kind::Length, unit),
                          "points": [point(d.points[0], unit), point(d.points[1], unit)]}),
                )
            }
        },
        _ => {
            let ps: Vec<Point3> = picks.iter().map(|r| r.point).collect::<Option<_>>().ok_or_else(|| {
                Error::new(Code::InvalidParam, "three or more picks are measured point to point: pick vertices or snap points")
            })?;
            let segments: Vec<Value> = ps
                .windows(2)
                .map(|w| {
                    json!({"distance": exact(w[0], w[1]),
                "points": [point(w[0], unit), point(w[1], unit)]})
                })
                .collect();
            let total: f64 = ps.windows(2).map(|w| w[0].distance(w[1])).sum();
            Ok(json!({"rule": "chain", "segments": segments,
                      "total": value(Measured::Exact(total), Kind::Length, unit)}))
        }
    }
}
