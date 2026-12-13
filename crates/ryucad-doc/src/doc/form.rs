//! A form (ryucad 42.B, design 1320): sheet-metal forms pressed into a
//! sheet-metal solid at each of a sketch's points, the sketch lying on a
//! flange's side. `shape` is `lanced_bridge`, `dimple`, `louvre` or
//! `extruded_hole` (ryucad 42.C), its sizes
//! top-level fields (a file's `kind` is its header, so the shape can't be
//! called that); `rotation` turns every place's length from the sketch's
//! `x`; `direction` `up` (out of the sketched side, written as nothing)
//! or `down`; `radius` the inner radius of its bends (the founder's
//! unless written); `kerf` a bridge's or louvre's lances' width (0.1 mm
//! unless written); `open_side` (`left` or `right` of its length, seen
//! from the sketched side) the side a louvre (always) or a bridge (lanced
//! on both sides unless written) is lanced on; it is not called `open`,
//! which a shell's request field already is.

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

/// Which long side a one-sided form is lanced on, seen from its sketched
/// side: left of its length, or right (ryucad 42.C).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

impl Side {
    pub fn as_str(self) -> &'static str {
        match self {
            Side::Left => "left",
            Side::Right => "right",
        }
    }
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
        open: Option<Side>,
    },
    Dimple {
        diameter: Quantity,
        depth: Quantity,
        angle: Option<Quantity>,
        hole: Option<Quantity>,
    },
    Louvre {
        length: Quantity,
        width: Quantity,
        height: Quantity,
        kerf: Option<Quantity>,
        open: Side,
    },
    ExtrudedHole {
        diameter: Quantity,
        height: Quantity,
    },
    /// Along `path` (ryucad 42.D): round unless `flat`.
    Bead {
        width: Quantity,
        depth: Quantity,
        flat: bool,
    },
    /// Round each of `loops` (ryucad 42.D).
    Offset { height: Quantity, ramp: Ramp },
    /// Round each of `loops` (ryucad 42.D).
    FlangedCutout { height: Quantity },
}

impl Shape {
    pub fn as_str(&self) -> &'static str {
        match self {
            Shape::LancedBridge { .. } => "lanced_bridge",
            Shape::Dimple { .. } => "dimple",
            Shape::Louvre { .. } => "louvre",
            Shape::ExtrudedHole { .. } => "extruded_hole",
            Shape::Bead { .. } => "bead",
            Shape::Offset { .. } => "offset",
            Shape::FlangedCutout { .. } => "flanged_cutout",
        }
    }

    /// Whether it is placed at points (not along a path or round loops).
    pub fn at_points(&self) -> bool {
        !matches!(
            self,
            Shape::Bead { .. } | Shape::Offset { .. } | Shape::FlangedCutout { .. }
        )
    }
}

/// A form feature.
#[derive(Clone, Debug, PartialEq)]
pub struct Form {
    pub target: Id,
    pub sketch: Id,
    /// A point form's places (empty for a path or region form).
    pub points: Vec<Id>,
    /// A bead's path: sketch entities in order (ryucad 42.D).
    pub path: Vec<Id>,
    /// An offset's or flanged cut-out's loops: an entity on each.
    pub loops: Vec<Id>,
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
    "open_side",
    "path",
    "loops",
    "profile",
    "rotation",
    "direction",
    "radius",
];

fn side(o: &mut Obj) -> Result<Option<Side>> {
    word(
        o,
        "open_side",
        |w| match w {
            "left" => Some(Side::Left),
            "right" => Some(Side::Right),
            _ => None,
        },
        "open_side is left or right",
    )
}

fn ramp(o: &mut Obj, default: Unit, env: &Env) -> Result<Ramp> {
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
    Ok(ramp)
}

fn angle(v: &Value, env: &Env, at: &str) -> Result<Quantity> {
    Quantity::from_json_as(v, Field::Angle, &|n| env.get(n)).map_err(|e| e.with("pointer", at))
}

impl Form {
    /// Its fields; up, the founder's radius, the default kerf and no
    /// rotation written as nothing.
    pub fn fields(&self) -> Value {
        let mut v = json!({"target": self.target, "sketch": self.sketch,
                           "shape": self.shape.as_str()});
        match &self.shape {
            Shape::LancedBridge {
                length,
                width,
                height,
                ramp,
                kerf,
                open,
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
                if let Some(s) = open {
                    v["open_side"] = json!(s.as_str());
                }
            }
            Shape::Louvre {
                length,
                width,
                height,
                kerf,
                open,
            } => {
                v["length"] = json!(length.text());
                v["width"] = json!(width.text());
                v["height"] = json!(height.text());
                if let Some(k) = kerf {
                    v["kerf"] = json!(k.text());
                }
                v["open_side"] = json!(open.as_str());
            }
            Shape::ExtrudedHole { diameter, height } => {
                v["diameter"] = json!(diameter.text());
                v["height"] = json!(height.text());
            }
            Shape::Bead { width, depth, flat } => {
                v["width"] = json!(width.text());
                v["depth"] = json!(depth.text());
                if *flat {
                    v["profile"] = json!("flat");
                }
            }
            Shape::Offset { height, ramp } => {
                v["height"] = json!(height.text());
                v["ramp"] = match ramp {
                    Ramp::Angle(a) => json!({"angle": a.text()}),
                    Ramp::Length(l) => json!({"length": l.text()}),
                };
            }
            Shape::FlangedCutout { height } => {
                v["height"] = json!(height.text());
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
        match &self.shape {
            Shape::Bead { .. } => v["path"] = json!(self.path),
            Shape::Offset { .. } | Shape::FlangedCutout { .. } => v["loops"] = json!(self.loops),
            _ => v["points"] = json!(self.points),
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
        let shape = match o.take("shape")?.as_str() {
            Some("lanced_bridge") => {
                let ramp = ramp(o, default, env)?;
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
                    open: side(o)?,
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
            Some("louvre") => Shape::Louvre {
                length: positive(
                    &o.take("length")?,
                    default,
                    env,
                    "/length",
                    "a louvre's length",
                )?,
                width: positive(
                    &o.take("width")?,
                    default,
                    env,
                    "/width",
                    "a louvre's width",
                )?,
                height: positive(
                    &o.take("height")?,
                    default,
                    env,
                    "/height",
                    "a louvre's height",
                )?,
                kerf: o
                    .take_opt("kerf")
                    .map(|v| positive(&v, default, env, "/kerf", "a kerf"))
                    .transpose()?,
                open: side(o)?.ok_or_else(|| {
                    invalid(
                        "/open_side",
                        "a louvre is open on one side: open_side is left or right",
                    )
                })?,
            },
            Some("extruded_hole") => Shape::ExtrudedHole {
                diameter: positive(
                    &o.take("diameter")?,
                    default,
                    env,
                    "/diameter",
                    "an extruded hole's diameter",
                )?,
                height: positive(
                    &o.take("height")?,
                    default,
                    env,
                    "/height",
                    "an extruded hole's height",
                )?,
            },
            Some("bead") => Shape::Bead {
                width: positive(&o.take("width")?, default, env, "/width", "a bead's width")?,
                depth: positive(&o.take("depth")?, default, env, "/depth", "a bead's depth")?,
                flat: word(
                    o,
                    "profile",
                    |w| match w {
                        "round" => Some(false),
                        "flat" => Some(true),
                        _ => None,
                    },
                    "profile is round or flat",
                )?
                .unwrap_or(false),
            },
            Some("offset") => Shape::Offset {
                height: positive(
                    &o.take("height")?,
                    default,
                    env,
                    "/height",
                    "an offset's height",
                )?,
                ramp: ramp(o, default, env)?,
            },
            Some("flanged_cutout") => Shape::FlangedCutout {
                height: positive(
                    &o.take("height")?,
                    default,
                    env,
                    "/height",
                    "a flanged cut-out's height",
                )?,
            },
            _ => {
                return Err(invalid(
                    "/shape",
                    "shape is lanced_bridge, dimple, louvre, extruded_hole, bead, offset or flanged_cutout",
                ));
            }
        };
        let (mut points_, mut path, mut loops) = (Vec::new(), Vec::new(), Vec::new());
        match &shape {
            Shape::Bead { .. } => path = entities(o.take("path")?, "/path", "path")?,
            Shape::Offset { .. } | Shape::FlangedCutout { .. } => {
                loops = entities(o.take("loops")?, "/loops", "loops")?
            }
            _ => points_ = points(o.take("points")?)?,
        }
        let points = points_;
        let rotation = if !shape.at_points() {
            None
        } else {
            o.take_opt("rotation")
                .map(|v| angle(&v, env, "/rotation"))
                .transpose()?
        };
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
            path,
            loops,
            shape,
            rotation,
            down,
            radius,
        })
    }
}

/// A bead's path or a form's loops: a non-empty list of sketch entity
/// IDs, each once.
fn entities(v: Value, at: &str, what: &str) -> Result<Vec<Id>> {
    let a = v.as_array().filter(|a| !a.is_empty()).ok_or_else(|| {
        invalid(
            at,
            &format!("{what} is a non-empty array of the sketch's entities"),
        )
    })?;
    let mut out: Vec<Id> = Vec::with_capacity(a.len());
    for (i, x) in a.iter().enumerate() {
        let at = format!("{at}/{i}");
        let id = x
            .as_str()
            .and_then(|s| Id::parse(s, "entity").ok())
            .ok_or_else(|| invalid(&at, "an entity is a sketch entity's ID"))?;
        if out.contains(&id) {
            return Err(invalid(&at, &format!("{id} is listed twice")));
        }
        out.push(id);
    }
    Ok(out)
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
                json!({"target": "p", "sketch": "s", "points": ["a"], "shape": "hat"}),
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

    #[test]
    fn louvres_extruded_holes_and_one_sided_bridges_round_trip() {
        for v in [
            json!({"target": "plate", "sketch": "s", "points": ["p1"], "shape": "louvre",
                   "length": "20 mm", "width": "6 mm", "height": "3 mm", "open_side": "left"}),
            json!({"target": "plate", "sketch": "s", "points": ["p1"], "shape": "louvre",
                   "length": "20 mm", "width": "6 mm", "height": "3 mm", "kerf": "0.2 mm",
                   "open_side": "right", "direction": "down"}),
            json!({"target": "plate", "sketch": "s", "points": ["p1", "p2"], "shape": "extruded_hole",
                   "diameter": "6 mm", "height": "3 mm"}),
            json!({"target": "plate", "sketch": "s", "points": ["p1"], "shape": "lanced_bridge",
                   "length": "25 mm", "width": "6 mm", "height": "5 mm", "ramp": {"angle": "45 deg"},
                   "open_side": "left"}),
        ] {
            assert_eq!(read(v.clone()).unwrap().fields(), v);
        }
    }

    #[test]
    fn a_louvre_needs_its_open_side_and_a_dimple_takes_none() {
        for (v, at) in [
            (
                json!({"target": "p", "sketch": "s", "points": ["a"], "shape": "louvre",
                       "length": "20 mm", "width": "6 mm", "height": "3 mm"}),
                "/open_side",
            ),
            (
                json!({"target": "p", "sketch": "s", "points": ["a"], "shape": "louvre",
                       "length": "20 mm", "width": "6 mm", "height": "3 mm", "open_side": "both"}),
                "/open_side",
            ),
            (
                json!({"target": "p", "sketch": "s", "points": ["a"], "shape": "dimple", "diameter": "8 mm",
                       "depth": "1 mm", "open_side": "left"}),
                "/open_side",
            ),
            (
                json!({"target": "p", "sketch": "s", "points": ["a"], "shape": "extruded_hole",
                       "diameter": "6 mm"}),
                "/height",
            ),
        ] {
            let e = read(v.clone()).unwrap_err();
            assert_eq!(e.details["pointer"], at, "{v} {e:?}");
        }
    }
    #[test]
    fn beads_offsets_and_flanged_cutouts_round_trip() {
        for v in [
            json!({"target": "plate", "sketch": "s", "path": ["l1", "a1", "l2"], "shape": "bead",
                   "width": "6 mm", "depth": "2 mm"}),
            json!({"target": "plate", "sketch": "s", "path": ["l1"], "shape": "bead",
                   "width": "10 mm", "depth": "2 mm", "profile": "flat", "direction": "down"}),
            json!({"target": "plate", "sketch": "s", "loops": ["l5"], "shape": "offset",
                   "height": "2 mm", "ramp": {"angle": "45 deg"}}),
            json!({"target": "plate", "sketch": "s", "loops": ["l5", "c1"], "shape": "flanged_cutout",
                   "height": "3 mm"}),
        ] {
            assert_eq!(read(v.clone()).unwrap().fields(), v);
        }
    }

    #[test]
    fn a_path_form_needs_its_path_and_takes_no_points() {
        for (v, at) in [
            (
                json!({"target": "p", "sketch": "s", "shape": "bead", "width": "6 mm", "depth": "2 mm"}),
                "/path",
            ),
            (
                json!({"target": "p", "sketch": "s", "points": ["p1"], "path": ["l1"], "shape": "bead",
                    "width": "6 mm", "depth": "2 mm"}),
                "/points",
            ),
            (
                json!({"target": "p", "sketch": "s", "shape": "offset", "height": "2 mm",
                    "ramp": {"angle": "45 deg"}}),
                "/loops",
            ),
            (
                json!({"target": "p", "sketch": "s", "path": ["l1"], "shape": "bead", "width": "6 mm",
                    "depth": "2 mm", "profile": "square"}),
                "/profile",
            ),
            (
                json!({"target": "p", "sketch": "s", "path": ["l1"], "shape": "bead", "width": "6 mm",
                    "depth": "2 mm", "rotation": "10 deg"}),
                "/rotation",
            ),
        ] {
            let e = read(v.clone()).unwrap_err();
            assert_eq!(e.details["pointer"], at, "{v} {e:?}");
        }
    }
}
