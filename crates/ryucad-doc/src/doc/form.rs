//! A form (ryucad 42.B, design 1320): sheet-metal forms pressed into a
//! sheet-metal solid at each of a sketch's points, the sketch lying on a
//! flange's side. `shape` is `lanced_bridge` or `dimple`, its sizes
//! top-level fields (a file's `kind` is its header, so the shape can't be
//! called that); `rotation` turns every place's length from the sketch's
//! `x`; `direction` `up` (out of the sketched side, written as nothing)
//! or `down`; `radius` the inner radius of its bends (the founder's
//! unless written); `kerf` a bridge's lances' width (0.1 mm unless
//! written).

use super::files::{Obj, invalid};
use super::id::Id;
use super::sheet_metal::{id_field, positive, word};
use crate::error::Result;
use crate::expr::Env;
use crate::units::{Field, Quantity, Unit};
use serde_json::{Value, json};

/// The feature format forms are new in.
pub const FORMAT: u64 = 29;

/// The kerf a bridge's lances take unless written, in millimetres.
pub const KERF_MM: f64 = 0.1;

/// A bridge's ramp: its angle from the sheet, or its run along it.
#[derive(Clone, Debug, PartialEq)]
pub enum Ramp {
    Angle(Quantity),
    Length(Quantity),
}

/// A form's shape and its sizes.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    LancedBridge {
        length: Quantity,
        width: Quantity,
        height: Quantity,
        ramp: Ramp,
        kerf: Option<Quantity>,
    },
    Dimple {
        diameter: Quantity,
        depth: Quantity,
        angle: Option<Quantity>,
        hole: Option<Quantity>,
    },
}

impl Shape {
    pub fn as_str(&self) -> &'static str {
        match self {
            Shape::LancedBridge { .. } => "lanced_bridge",
            Shape::Dimple { .. } => "dimple",
        }
    }
}

/// A form feature.
#[derive(Clone, Debug, PartialEq)]
pub struct Form {
    pub target: Id,
    pub sketch: Id,
    pub points: Vec<Id>,
    pub shape: Shape,
    pub rotation: Option<Quantity>,
    pub down: bool,
    pub radius: Option<Quantity>,
}

/// The fields a request may give a form.
pub const REQUEST_FIELDS: &[&str] = &[
    "target",
    "targets",
    "sketch",
    "points",
    "shape",
    "length",
    "width",
    "height",
    "ramp",
    "kerf",
    "diameter",
    "depth",
    "angle",
    "hole_diameter",
    "rotation",
    "direction",
    "radius",
];

fn angle(v: &Value, env: &Env, at: &str) -> Result<Quantity> {
    Quantity::from_json_as(v, Field::Angle, &|n| env.get(n)).map_err(|e| e.with("pointer", at))
}

impl Form {
    /// Its fields; up, the founder's radius, the default kerf and no
    /// rotation written as nothing.
    pub fn fields(&self) -> Value {
        let mut v = json!({"target": self.target, "sketch": self.sketch, "points": self.points,
                           "shape": self.shape.as_str()});
        match &self.shape {
            Shape::LancedBridge {
                length,
                width,
                height,
                ramp,
                kerf,
            } => {
                v["length"] = json!(length.text());
                v["width"] = json!(width.text());
                v["height"] = json!(height.text());
                v["ramp"] = match ramp {
                    Ramp::Angle(a) => json!({"angle": a.text()}),
                    Ramp::Length(l) => json!({"length": l.text()}),
                };
                if let Some(k) = kerf {
                    v["kerf"] = json!(k.text());
                }
            }
            Shape::Dimple {
                diameter,
                depth,
                angle,
                hole,
            } => {
                v["diameter"] = json!(diameter.text());
                v["depth"] = json!(depth.text());
                if let Some(a) = angle {
                    v["angle"] = json!(a.text());
                }
                if let Some(h) = hole {
                    v["hole_diameter"] = json!(h.text());
                }
            }
        }
        if let Some(r) = &self.rotation {
            v["rotation"] = json!(r.text());
        }
        if self.down {
            v["direction"] = json!("down");
        }
        if let Some(r) = &self.radius {
            v["radius"] = json!(r.text());
        }
        v
    }

    #[doc(hidden)]
    pub fn from_fields(o: &mut Obj, default: Unit, env: &Env) -> Result<Form> {
        let target = id_field(o, "target")?;
        let sketch = id_field(o, "sketch")?;
        let points = points(o.take("points")?)?;
        let shape = match o.take("shape")?.as_str() {
            Some("lanced_bridge") => {
                let ramp = o.take("ramp")?;
                let mut r = Obj::new(&ramp, "/ramp")?;
                let ramp = match (r.take_opt("angle"), r.take_opt("length")) {
                    (Some(a), None) => Ramp::Angle(angle(&a, env, "/ramp/angle")?),
                    (None, Some(l)) => Ramp::Length(positive(
                        &l,
                        default,
                        env,
                        "/ramp/length",
                        "a ramp's length",
                    )?),
                    _ => return Err(invalid("/ramp", "ramp is {angle} or {length}, one of them")),
                };
                r.finish()?;
                Shape::LancedBridge {
                    length: positive(
                        &o.take("length")?,
                        default,
                        env,
                        "/length",
                        "a bridge's length",
                    )?,
                    width: positive(
                        &o.take("width")?,
                        default,
                        env,
                        "/width",
                        "a bridge's width",
                    )?,
                    height: positive(
                        &o.take("height")?,
                        default,
                        env,
                        "/height",
                        "a bridge's height",
                    )?,
                    ramp,
                    kerf: o
                        .take_opt("kerf")
                        .map(|v| positive(&v, default, env, "/kerf", "a kerf"))
                        .transpose()?,
                }
            }
            Some("dimple") => Shape::Dimple {
                diameter: positive(
                    &o.take("diameter")?,
                    default,
                    env,
                    "/diameter",
                    "a dimple's diameter",
                )?,
                depth: positive(
                    &o.take("depth")?,
                    default,
                    env,
                    "/depth",
                    "a dimple's depth",
                )?,
                angle: o
                    .take_opt("angle")
                    .map(|v| angle(&v, env, "/angle"))
                    .transpose()?,
                hole: o
                    .take_opt("hole_diameter")
                    .map(|v| positive(&v, default, env, "/hole_diameter", "a hole's diameter"))
                    .transpose()?,
            },
            _ => return Err(invalid("/shape", "shape is lanced_bridge or dimple")),
        };
        let rotation = o
            .take_opt("rotation")
            .map(|v| angle(&v, env, "/rotation"))
            .transpose()?;
        let down = word(
            o,
            "direction",
            |w| match w {
                "up" => Some(false),
                "down" => Some(true),
                _ => None,
            },
            "direction is up or down",
        )?
        .unwrap_or(false);
        let radius = o
            .take_opt("radius")
            .map(|v| positive(&v, default, env, "/radius", "an inner bend radius"))
            .transpose()?;
        Ok(Form {
            target,
            sketch,
            points,
            shape,
            rotation,
            down,
            radius,
        })
    }
}

/// A form's points: a non-empty list of sketch point IDs, each once.
fn points(v: Value) -> Result<Vec<Id>> {
    let a = v.as_array().filter(|a| !a.is_empty()).ok_or_else(|| {
        invalid(
            "/points",
            "points is a non-empty array of the sketch's points",
        )
    })?;
    let mut out: Vec<Id> = Vec::with_capacity(a.len());
    for (i, x) in a.iter().enumerate() {
        let at = format!("/points/{i}");
        let id = x
            .as_str()
            .and_then(|s| Id::parse(s, "entity").ok())
            .ok_or_else(|| invalid(&at, "a point is a sketch entity's ID"))?;
        if out.contains(&id) {
            return Err(invalid(&at, &format!("{id} is listed twice")));
        }
        out.push(id);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::files::Obj;
    use crate::expr::Env;
    use crate::units::Unit;
    use serde_json::json;

    fn read(v: Value) -> Result<Form> {
        let mut o = Obj::new(&v, "")?;
        let f = Form::from_fields(&mut o, Unit::Mm, &Env::empty())?;
        o.finish()?;
        Ok(f)
    }

    #[test]
    fn a_bridge_and_a_dimple_round_trip_their_defaults_written_as_nothing() {
        let bridge = json!({"target": "plate", "sketch": "s", "points": ["p1", "p2"], "shape": "lanced_bridge",
                            "length": "25 mm", "width": "6 mm", "height": "5 mm", "ramp": {"angle": "45 deg"}});
        let f = read(bridge.clone()).unwrap();
        assert_eq!(f.fields(), bridge);
        let dimple = json!({"target": "plate", "sketch": "s", "points": ["p1"], "shape": "dimple",
                            "diameter": "8 mm", "depth": "1.5 mm", "angle": "90 deg", "hole_diameter": "3 mm",
                            "direction": "down", "radius": "0.5 mm", "rotation": "30 deg"});
        assert_eq!(read(dimple.clone()).unwrap().fields(), dimple);
    }

    #[test]
    fn what_a_form_cant_be_is_refused_at_its_pointer() {
        for (v, at) in [
            (
                json!({"target": "p", "sketch": "s", "points": [], "shape": "dimple", "diameter": "8 mm", "depth": "1 mm"}),
                "/points",
            ),
            (
                json!({"target": "p", "sketch": "s", "points": ["a"], "shape": "louvre"}),
                "/shape",
            ),
            (
                json!({"target": "p", "sketch": "s", "points": ["a"], "shape": "dimple", "diameter": "-8 mm", "depth": "1 mm"}),
                "/diameter",
            ),
            (
                json!({"target": "p", "sketch": "s", "points": ["a"], "shape": "lanced_bridge", "length": "25 mm",
                       "width": "6 mm", "height": "5 mm", "ramp": {"angle": "45 deg", "length": "5 mm"}}),
                "/ramp",
            ),
            (
                json!({"target": "p", "sketch": "s", "points": ["a"], "shape": "dimple", "diameter": "8 mm",
                       "depth": "1 mm", "width": "6 mm"}),
                "/width",
            ),
            (
                json!({"target": "p", "sketch": "s", "points": ["a", "a"], "shape": "dimple", "diameter": "8 mm", "depth": "1 mm"}),
                "/points/1",
            ),
        ] {
            let e = read(v.clone()).unwrap_err();
            assert_eq!(e.details["pointer"], at, "{v} {e:?}");
        }
    }
}
