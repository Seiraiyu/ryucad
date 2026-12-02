//! `measure`'s auto rules (design 1087): what one or two picks measure by
//! default, named in the answer's `rule`, and the headline values they add.

use super::pick::Resolved;
use super::{Kind, point, value};
use crate::error::{Code, Error, Result};
use crate::units::Unit;
use ryukei::measure::{self as kernel, EdgeShape, FaceShape, Properties, Value as Measured};
use serde_json::{Value, json};

/// The rule for one or two plain references `legacy` answered, and its
/// headline values.
pub fn annotate(v: &mut Value, picks: &[Resolved], unit: Unit) {
    if let Some(k) = v["kind"]
        .as_str()
        .filter(|k| matches!(*k, "hole" | "path" | "helix") || k.starts_with("datum"))
    {
        v["rule"] = json!(k);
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
        // Task 15 fills two picks in.
        _ => "min",
    });
}

/// Picks that are points, or chains of them (Task 15 adds two and more).
pub fn points(picks: &[Resolved], unit: Unit) -> Result<Value> {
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
        _ => Err(Error::new(
            Code::InvalidParam,
            "measured point to point in Task 15",
        )),
    }
}
