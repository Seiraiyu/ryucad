//! `measure`: an entity's properties, or the distance and angle between
//! two, from ryukei's [`ryukei::measure`]; and what [`crate::mass`] and
//! [`crate::clearance`] share: references resolved to placed bodies, and
//! values written in meters and the project's default unit.
//!
//! A reference is any entity reference (`<part>/<solid>/<name>`,
//! `<asm>/<path>/…/<solid>/<name>`), a part's solid as a whole
//! (`<part>/<solid>`), or an occurrence as a whole (`<asm>/<path>`, every
//! solid it places). An occurrence's entity is placed by its pose, so
//! distances across occurrences are in the assembly's frame.

pub mod frame;
pub mod modes;
pub mod pick;
pub mod rules;

use crate::doc::files::PartKind;
use crate::doc::id::Id;
use crate::entity::{EntityRef, Target};
use crate::error::{Code, Error, Result};
use crate::rebuild::Built;
use crate::session::Session;
use crate::units::Unit;
use ryukei::geom::{Point3, Rigid, UnitVector3, Vector3};
use ryukei::measure::{
    self as kernel, EdgeShape, Entity, FaceShape, Properties, Value as Measured,
};
use ryukei::name::Name;
use ryukei::topo::EntityId;
use serde_json::{Value, json};
use std::sync::Arc;

/// One body a reference reaches: its solid, the entity of it, and where
/// the reference's model puts it.
#[derive(Clone, Debug)]
pub struct Located {
    /// The part whose solid it is: whose material it takes.
    pub part: Id,
    /// The revision of that part it is placed at.
    pub rev: crate::doc::assembly::Rev,
    pub solid: Id,
    pub built: Arc<Built>,
    pub entity: Entity,
    pub pose: Rigid,
    /// `face`, `edge`, `vertex`, `solid` or `occurrence`.
    pub kind: &'static str,
}

/// The entity of `body` named by 32 hex digits.
fn named(body: &ryukei::topo::Body, name: &str) -> Option<Entity> {
    let n = Name::from_u128(u128::from_str_radix(name, 16).ok()?);
    Some(match body.by_name(n)? {
        EntityId::Face(f) => Entity::Face(f),
        EntityId::Edge(e) => Entity::Edge(e),
        EntityId::Vertex(v) => Entity::Vertex(v),
        _ => return None,
    })
}

/// The bodies `reference` reaches in the session's current rebuild; its
/// faults are [`EntityRef::resolve`]'s (`not_found` with how far it got).
pub fn locate(session: &mut Session, reference: &str) -> Result<Vec<Located>> {
    locate_at(session, reference, &crate::doc::assembly::Rev::Working)
}

/// [`locate`] in the model `rev` gives (a drawing's view pinned at a
/// label reads its faces there).
pub fn locate_at(
    session: &mut Session,
    reference: &str,
    rev: &crate::doc::assembly::Rev,
) -> Result<Vec<Located>> {
    let r = EntityRef::parse(reference)?;
    let assembly = crate::part::part_kind(session.project().part(&r.part)?) == PartKind::Assembly;
    // A part's inserted solid by its key, whole or with a name, at any
    // depth (#1700): read against the keys its model shows, before the
    // segment count would read it as something else.
    if !assembly {
        let model = session.model(&r.part, rev)?;
        let keys = shown_keys(&model);
        if let Some((key, name)) = crate::entity::solid_in_part(reference, &keys) {
            let mut out = Vec::new();
            for o in model.occurrences.iter().filter(|o| o.path.is_empty()) {
                for s in o.solids.iter().filter(|s| s.founder == key) {
                    let (entity, kind) = match &name {
                        None => (Entity::Body, "solid"),
                        Some(n) => match named(&s.built.body, n) {
                            Some(e @ Entity::Face(_)) => (e, "face"),
                            Some(e @ Entity::Edge(_)) => (e, "edge"),
                            Some(e) => (e, "vertex"),
                            None => continue,
                        },
                    };
                    out.push(Located {
                        part: o.part.clone(),
                        rev: o.rev.clone(),
                        solid: s.founder.clone(),
                        built: s.built.clone(),
                        entity,
                        pose: o.pose,
                        kind,
                    });
                }
            }
            if out.is_empty() {
                return Err(Error::new(
                    Code::NotFound,
                    format!("{reference}: solid {key} has no such entity"),
                )
                .with("entity", reference)
                .with("solids", &keys));
            }
            return Ok(out);
        }
    }
    let whole_solid = !assembly && (r.is_occurrence() || !r.path.is_empty());
    // Resolving judges the working files; at another revision the model's
    // own names decide (a sketch entity there reaches no solid).
    if !whole_solid && *rev == crate::doc::assembly::Rev::Working {
        match r.resolve(session)? {
            Target::Sketch(_) => {
                return Err(Error::new(
                    Code::InvalidParam,
                    format!("{reference} is a sketch entity: measure a face, edge or vertex, a solid or an occurrence"),
                )
                .with("entity", reference));
            }
            Target::Body(_) | Target::Occurrence | Target::Datum(_) => {}
        }
    }
    let r = if assembly { r.in_assembly() } else { r };
    let model = session.model(&r.part, rev)?;
    let mut out = Vec::new();
    for o in &model.occurrences {
        let take = match (assembly, r.is_occurrence()) {
            (true, true) => o.path.starts_with(&r.path),
            (true, false) => o.path == r.path,
            (false, _) => o.path.is_empty(),
        };
        if !take {
            continue;
        }
        for s in &o.solids {
            let (entity, kind) = if r.is_occurrence() && assembly {
                (Entity::Body, "occurrence")
            } else if whole_solid {
                if s.founder != r.feature {
                    continue;
                }
                (Entity::Body, "solid")
            } else {
                if s.founder != r.feature {
                    continue;
                }
                let Some(e) = named(&s.built.body, &r.name) else {
                    continue;
                };
                let kind = match e {
                    Entity::Face(_) => "face",
                    Entity::Edge(_) => "edge",
                    _ => "vertex",
                };
                (e, kind)
            };
            out.push(Located {
                part: o.part.clone(),
                rev: o.rev.clone(),
                solid: s.founder.clone(),
                built: s.built.clone(),
                entity,
                pose: o.pose,
                kind,
            });
        }
    }
    if out.is_empty() {
        let mut e = Error::new(Code::NotFound, format!("{reference} reaches no solid"))
            .with("entity", reference);
        if !assembly {
            let keys = shown_keys(&model);
            let list: Vec<&str> = keys.iter().map(Id::as_str).collect();
            e.message = format!(
                "{reference} reaches no solid; the part's solids are {}",
                list.join(", ")
            );
            e = e.with("solids", list);
        }
        return Err(e);
    }
    Ok(out)
}

/// The solid keys a part's model shows: its founders' and its inserted
/// solids' (`<insert>/<key>`, #1700).
fn shown_keys(model: &crate::assembly::Model) -> Vec<Id> {
    model
        .occurrences
        .iter()
        .filter(|o| o.path.is_empty())
        .flat_map(|o| o.solids.iter().map(|s| s.founder.clone()))
        .collect()
}

/// `measure_failed` for a kernel refusal, naming the references.
pub fn failed(e: ryukei::Error, entities: &[&str]) -> Error {
    let reason = match &e {
        ryukei::Error::InvalidMeasure(m) => match m {
            ryukei::MeasureError::NotAnEntity => "not_an_entity",
            ryukei::MeasureError::Unsupported => "unsupported",
            ryukei::MeasureError::MeshTooLarge { .. } => "mesh_too_large",
            ryukei::MeasureError::FaceUnmeshed { .. } => "face_unmeshed",
            ryukei::MeasureError::Uncertain => "uncertain",
        },
        _ => "unsupported",
    };
    let out = Error::new(
        Code::MeasureFailed,
        format!("can't measure {}: {e}", entities.join(" and ")),
    )
    .with("reason", reason)
    .with("kernel", e.to_string())
    .with("entities", entities);
    match e {
        ryukei::Error::InvalidMeasure(ryukei::MeasureError::MeshTooLarge { triangles }) => {
            out.with("triangles", triangles)
        }
        ryukei::Error::InvalidMeasure(ryukei::MeasureError::FaceUnmeshed { face, .. }) => {
            out.with("face", face.to_string())
        }
        _ => out,
    }
}

/// A number as output writes it in the default unit: ten significant
/// digits, shortest.
pub fn number(x: f64) -> String {
    let r: f64 = format!("{x:.9e}").parse().unwrap_or(x);
    if r == 0.0 {
        "0".to_owned()
    } else if r.abs() < 1e-6 || r.abs() >= 1e15 {
        format!("{r:e}")
    } else {
        format!("{r}")
    }
}

/// What a measured value is: its SI key and how the default unit writes
/// it (`mm`, `mm^2`, `mm^3`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Length,
    Area,
    Volume,
    Angle,
    Mass,
    Inertia,
}

impl Kind {
    fn key(self) -> &'static str {
        match self {
            Kind::Length => "m",
            Kind::Area => "m2",
            Kind::Volume => "m3",
            Kind::Angle => "rad",
            Kind::Mass => "kg",
            Kind::Inertia => "kg_m2",
        }
    }

    /// The factor from SI to the unit `value` is written in, and its
    /// name.
    fn shown(self, unit: Unit) -> (f64, String) {
        let f = unit.factor();
        let u = unit.as_str();
        match self {
            Kind::Length => (f, u.to_owned()),
            Kind::Area => (f * f, format!("{u}^2")),
            Kind::Volume => (f * f * f, format!("{u}^3")),
            Kind::Angle => (crate::units::DEG, "deg".to_owned()),
            Kind::Mass => (1.0, "kg".to_owned()),
            Kind::Inertia => (f * f, format!("kg {u}^2")),
        }
    }
}

/// A measured value: `{"value": "12.5 mm", "m": 0.0125, "exact": true}`,
/// or with `"bound_m": …` (in the same SI unit) instead of `exact`.
pub fn value(v: Measured, kind: Kind, unit: Unit) -> Value {
    let (f, name) = kind.shown(unit);
    let mut out = json!({"value": format!("{} {name}", number(v.value() / f))});
    out[kind.key()] = json!(v.value());
    match v {
        Measured::Exact(_) => out["exact"] = json!(true),
        Measured::Bounded { bound, .. } => out[format!("bound_{}", kind.key())] = json!(bound),
    }
    out
}

/// A point: `{"m": [x, y, z], "value": "(1 mm, 2 mm, 3 mm)"}`.
pub fn point(p: Point3, unit: Unit) -> Value {
    let f = unit.factor();
    let u = unit.as_str();
    // Rounding's dust beside the point's size is written as 0.
    let size = p.x.abs().max(p.y.abs()).max(p.z.abs());
    let c = |x: f64| number(if x.abs() <= 1e-12 * size { 0.0 } else { x / f });
    json!({
        "m": [p.x, p.y, p.z],
        "value": format!("({} {u}, {} {u}, {} {u})", c(p.x), c(p.y), c(p.z)),
    })
}

/// Every length of an answer in the project's unit too (#1637), beside
/// the metres, which stay:
/// - beside a key `<k>_m` its `<k>`;
/// - beside `m` its `value`;
/// - beside each key of `bare` (metres under a plain name) its `<k>_value`.
///
/// A number is written `"12 mm"`, a list of numbers `"(1 mm, 2 mm, 3 mm)"`,
/// a list of such lists a list of those texts. Anything else (`null`,
/// text, an object) is left alone, and so is a sibling already there.
/// A file's own content (an object whose `kind` is `ryucad.…`, such as a
/// view, or a fragment an agent copies into a file, such as a pose) is
/// written back as read, so it never gets one.
pub fn with_units(v: &mut Value, unit: Unit, bare: &[&str]) {
    match v {
        Value::Array(xs) => xs.iter_mut().for_each(|x| with_units(x, unit, bare)),
        Value::Object(o) => {
            if is_file(o) {
                return;
            }
            for x in o.values_mut() {
                with_units(x, unit, bare);
            }
            let adds: Vec<(String, Value)> = o
                .iter()
                .filter_map(|(k, x)| {
                    let sibling = if k == "m" {
                        "value".to_owned()
                    } else if let Some(s) = k.strip_suffix("_m") {
                        s.to_owned()
                    } else if bare.contains(&k.as_str()) {
                        format!("{k}_value")
                    } else {
                        return None;
                    };
                    if o.contains_key(&sibling) {
                        return None;
                    }
                    Some((sibling, length_text(x, unit)?))
                })
                .collect();
            for (k, t) in adds {
                o.insert(k, t);
            }
        }
        _ => {}
    }
}

/// Whether `o` is a file's own content, which a strict reader takes back
/// from an answer and which must keep no sibling: its `kind` is
/// `ryucad.…`; or it is one of the pieces of a file that answers carry
/// bare, each read by a reader that refuses any other field:
/// - a pose (`origin_m`, `z` and `x` alone), which an agent copies from
///   `assembly.solve` into an instance file;
/// - a section plane (`origin_m` and `normal` alone), which a window
///   reads from a participant's `sections` (`section::Plane`) and a view
///   file holds;
/// - a mark (`in` and its `xy_m` or `points_m`), which the app reads
///   from an annotation's listing and a markup (`redline::Marks`);
/// - a view (`eye_m`, `target_m` and `up`), which an annotation's
///   listing gives without its file's header (`views::ViewFile`).
fn is_file(o: &serde_json::Map<String, Value>) -> bool {
    let only = |keys: &[&str]| o.len() == keys.len() && keys.iter().all(|k| o.contains_key(*k));
    let pose = only(&["origin_m", "z", "x"]);
    let plane = only(&["origin_m", "normal"]);
    let mark = o.contains_key("in") && (o.contains_key("xy_m") || o.contains_key("points_m"));
    let view = ["eye_m", "target_m", "up"]
        .iter()
        .all(|k| o.contains_key(*k));
    pose || plane
        || mark
        || view
        || o.get("kind")
            .and_then(Value::as_str)
            .is_some_and(|k| k.starts_with("ryucad."))
}

/// The first length [`with_units`] would have given a sibling and that
/// has none: a `<k>_m` without `<k>`, an `m` without `value`, as its
/// path. A file's own content is skipped, as `with_units` skips it.
pub fn check_units(v: &Value) -> std::result::Result<(), String> {
    fn go(v: &Value, at: &str) -> std::result::Result<(), String> {
        match v {
            Value::Object(o) if is_file(o) => Ok(()),
            Value::Object(o) => {
                for (k, x) in o {
                    let want = if k == "m" {
                        Some("value".to_owned())
                    } else {
                        k.strip_suffix("_m").map(str::to_owned)
                    };
                    if let Some(w) = want
                        && length_text(x, Unit::Mm).is_some()
                        && !o.contains_key(&w)
                    {
                        return Err(format!("{at}/{k}"));
                    }
                    go(x, &format!("{at}/{k}"))?;
                }
                Ok(())
            }
            Value::Array(xs) => xs
                .iter()
                .enumerate()
                .try_for_each(|(i, x)| go(x, &format!("{at}/{i}"))),
            _ => Ok(()),
        }
    }
    go(v, "")
}

/// A length, a point's lengths, or a list of points, as [`with_units`]
/// writes them; `None` for anything else.
pub fn length_text(x: &Value, unit: Unit) -> Option<Value> {
    if let Value::Array(xs) = x
        && !xs.is_empty()
        && xs.iter().all(Value::is_array)
    {
        return xs
            .iter()
            .map(|p| length_text(p, unit))
            .collect::<Option<Vec<_>>>()
            .map(Value::Array);
    }
    let (f, u) = (unit.factor(), unit.as_str());
    match x {
        Value::Number(n) => Some(Value::String(format!("{} {u}", number(n.as_f64()? / f)))),
        Value::Array(xs) if !xs.is_empty() => {
            let ns: Vec<f64> = xs.iter().map(Value::as_f64).collect::<Option<_>>()?;
            // Rounding's dust beside the point's size is written as 0, as
            // `point` writes it.
            let size = ns.iter().fold(0.0f64, |a, x| a.max(x.abs()));
            let c: Vec<String> = ns
                .iter()
                .map(|x| {
                    let x = if x.abs() <= 1e-12 * size { 0.0 } else { x / f };
                    format!("{} {u}", number(x))
                })
                .collect();
            Some(Value::String(format!("({})", c.join(", "))))
        }
        _ => None,
    }
}

fn direction(d: UnitVector3) -> Value {
    let d = d.get();
    json!([d.x, d.y, d.z])
}

/// Warns `mass_uncertain` when the volume or the area `v` answers for
/// `of` may be off by as much as it is (#2424).
fn doubt(v: &mut Value, of: &str, field: bool) {
    let unsure: Vec<&str> = [("volume", Kind::Volume), ("area", Kind::Area)]
        .into_iter()
        .filter(|(name, kind)| {
            let q = &v[*name];
            q.is_object()
                && crate::mass::meaningless(Measured::Bounded {
                    value: q[kind.key()].as_f64().unwrap_or(f64::NAN),
                    bound: q[format!("bound_{}", kind.key())].as_f64().unwrap_or(0.0),
                })
        })
        .map(|(name, _)| name)
        .collect();
    if !unsure.is_empty() {
        v["warnings"] = json!([crate::mass::uncertain(of, &unsure, field)]);
    }
}

/// An entity's properties, placed by `pose`.
fn properties(l: &Located, unit: Unit) -> Result<Value> {
    let body = &l.built.body;
    let p = kernel::properties(body, l.entity).map_err(|e| failed(e, &[]))?;
    let pose = &l.pose;
    let at = |q: Point3| point(pose.apply_point(q), unit);
    let dir = |d: UnitVector3| direction(pose.apply_unit(d));
    let len = |x: f64| value(Measured::Exact(x), Kind::Length, unit);
    let ang = |x: f64| value(Measured::Exact(x), Kind::Angle, unit);
    Ok(match p {
        Properties::Vertex { point } => json!({"point": at(point)}),
        Properties::Edge {
            length,
            start,
            end,
            shape,
        } => {
            let shape = match shape {
                EdgeShape::Line { direction } => {
                    json!({"type": "line", "direction": dir(direction)})
                }
                EdgeShape::Arc {
                    centre,
                    axis,
                    radius,
                    angle,
                } => json!({"type": "arc", "centre": at(centre), "axis": dir(axis),
                            "radius": len(radius), "angle": ang(angle)}),
                EdgeShape::Ellipse {
                    centre,
                    axis,
                    major_axis,
                    major,
                    minor,
                    angle,
                } => json!({"type": "ellipse", "centre": at(centre), "axis": dir(axis),
                            "major_axis": dir(major_axis), "major": len(major),
                            "minor": len(minor), "angle": ang(angle)}),
                _ => json!({"type": "spline"}),
            };
            json!({"length": value(length, Kind::Length, unit), "start": at(start),
                   "end": at(end), "shape": shape})
        }
        Properties::Face { area, shape } => {
            let shape = match shape {
                FaceShape::Plane { origin, normal } => {
                    json!({"type": "plane", "origin": at(origin), "normal": dir(normal)})
                }
                FaceShape::Cylinder {
                    origin,
                    axis,
                    radius,
                } => json!({"type": "cylinder", "origin": at(origin), "axis": dir(axis),
                            "radius": len(radius)}),
                FaceShape::Cone {
                    apex,
                    axis,
                    half_angle,
                } => json!({"type": "cone", "apex": at(apex), "axis": dir(axis),
                            "half_angle": ang(half_angle)}),
                FaceShape::Sphere { centre, radius } => {
                    json!({"type": "sphere", "centre": at(centre), "radius": len(radius)})
                }
                FaceShape::Torus {
                    centre,
                    axis,
                    major,
                    minor,
                } => json!({"type": "torus", "centre": at(centre), "axis": dir(axis),
                            "major": len(major), "minor": len(minor)}),
                _ => json!({"type": "other"}),
            };
            json!({"area": value(area, Kind::Area, unit), "shape": shape})
        }
        Properties::Body { volume, area } => json!({
            "volume": value(volume, Kind::Volume, unit),
            "area": value(area, Kind::Area, unit),
        }),
        // A reference import's body (design 364): an area, no volume.
        Properties::Sheet { area } => {
            let mut v = json!({"area": value(area, Kind::Area, unit)});
            if l.built.reference {
                v["reference"] = json!(true);
            }
            v
        }
    })
}

/// Where an entity's centre is, for measuring between holes (#1053): a
/// circular edge's or a sphere's centre as a point, a cylinder's axis as a
/// line, placed by the entity's pose. `None` for any other entity.
fn centre_of(l: &Located) -> Option<Flat> {
    centre_of_side(&pick::Side::of(l))
}

/// [`centre_of`] for a placed side.
pub(super) fn centre_of_side(s: &pick::Side) -> Option<Flat> {
    let pose = &s.pose;
    match kernel::properties(s.holder.body(), s.entity).ok()? {
        Properties::Edge {
            shape: EdgeShape::Arc { centre, .. },
            ..
        }
        | Properties::Face {
            shape: FaceShape::Sphere { centre, .. },
            ..
        } => Some(Flat::Point(pose.apply_point(centre))),
        Properties::Face {
            shape: FaceShape::Cylinder { origin, axis, .. },
            ..
        } => Some(Flat::Line(
            pose.apply_point(origin),
            pose.apply_unit(axis).get(),
        )),
        _ => None,
    }
}

/// `measure`'s `centres` between two entities that have them: the distance
/// between their centres or axes and its two points, and for two axes
/// whether they are parallel, with `axis_distance` (a hole's spacing).
/// `near` is the nearest distance's two points: a cylinder's origin is any
/// point of its axis, so an axis is taken from the point of it by its face,
/// and parallel axes' points lie by the faces.
pub(super) fn centres(a: Flat, b: Flat, near: [Point3; 2], unit: Unit) -> Value {
    use ryukei::tol::ANGULAR_RESOLUTION;
    let by = |c: Flat, q: Point3| match c {
        Flat::Line(o, d) => Flat::Line(o + d * (q - o).dot(d), d),
        c => c,
    };
    let (a, b) = (by(a, near[0]), by(b, near[1]));
    let (gap, pts) = flat_distance(a, b);
    let mut v = json!({
        "distance": value(Measured::Exact(gap), Kind::Length, unit),
        "points": [point(pts[0], unit), point(pts[1], unit)],
    });
    if let (Flat::Line(_, u), Flat::Line(_, w)) = (a, b) {
        v["parallel"] = json!(u.cross(w).length() <= ANGULAR_RESOLUTION);
        v["axis_distance"] = v["distance"].clone();
    }
    v
}

/// The sum of bounded values: values add, bounds add.
fn sum(vs: impl IntoIterator<Item = Measured>) -> Measured {
    let (mut v, mut b, mut exact) = (0.0, 0.0, true);
    for x in vs {
        v += x.value();
        b += x.bound();
        exact &= matches!(x, Measured::Exact(_));
    }
    if exact {
        Measured::Exact(v)
    } else {
        Measured::Bounded { value: v, bound: b }
    }
}

/// The distance between two references, each reaching one or more
/// bodies: the least over every pair, its bound reaching down to the
/// least lower end.
fn distance(
    a: &[Located],
    b: &[Located],
    refs: &[&str],
    preview: bool,
) -> Result<kernel::Distance> {
    let mut best: Option<kernel::Distance> = None;
    let mut low = f64::INFINITY;
    for x in a {
        for y in b {
            let d = kernel::distance(
                (&x.built.body, x.entity, &x.pose),
                (&y.built.body, y.entity, &y.pose),
                &kernel::DistanceOptions {
                    closed_only: preview,
                    ..Default::default()
                },
            )
            .map_err(|e| {
                let unsupported = matches!(
                    e,
                    ryukei::Error::InvalidMeasure(ryukei::MeasureError::Unsupported)
                );
                let err = failed(e, refs);
                if preview && unsupported {
                    err.with("reason", "preview")
                } else {
                    err
                }
            })?;
            low = low.min(d.distance.value() - d.distance.bound());
            if best.is_none_or(|b| d.distance.value() < b.distance.value()) {
                best = Some(d);
            }
        }
    }
    let mut d = best.expect("each side reaches a body");
    if a.len() * b.len() > 1 && d.distance.bound() > 0.0 {
        let v = d.distance.value();
        d.distance = Measured::Bounded {
            value: v,
            bound: v - low.max(0.0),
        };
    }
    Ok(d)
}

/// What a datum measure takes of a side: a point, a line (a point and a
/// unit direction) or a plane (a point and a unit normal), in the
/// reference's model's frame.
#[derive(Clone, Copy, Debug)]
pub(super) enum Flat {
    Point(Point3),
    Line(Point3, ryukei::geom::Vector3),
    Plane(Point3, ryukei::geom::Vector3),
}

impl Flat {
    /// A point of it: a point's own, a line's or a plane's origin.
    pub(super) fn anchor(&self) -> Point3 {
        match *self {
            Flat::Point(p) | Flat::Line(p, _) | Flat::Plane(p, _) => p,
        }
    }
}

/// A side of a datum measure: its flat geometry, what it is, and a
/// coordinate system's frame.
type Side = (Flat, &'static str, Option<ryukei::geom::Frame>);

/// The sketch point `reference` names, placed in the model it starts at:
/// `<part>/<sketch>/<point>`, or through an assembly's instances
/// `<assembly>/<instance>/…/<sketch>/<point>` (placed by the occurrence's
/// pose, as a datum is). `None` for anything else, which measures as it
/// always has: a sketch's line, arc or circle is still refused by
/// [`locate`] (ryucad 46.C).
fn sketch_point(s: &mut Session, reference: &str) -> Result<Option<Point3>> {
    let segments: Vec<&str> = reference.split('/').collect();
    let [first, path @ .., sketch, entity] = segments.as_slice() else {
        return Ok(None);
    };
    let (Ok(part), Ok(sketch), Ok(entity)) = (
        Id::parse(first, "part"),
        Id::parse(sketch, "feature"),
        Id::parse(entity, "entity"),
    ) else {
        return Ok(None);
    };
    let Some(p) = s.project().parts.get(&part) else {
        return Ok(None);
    };
    let (leaf, pose) = if crate::part::part_kind(p) == PartKind::Assembly {
        if path.is_empty() {
            return Ok(None);
        }
        let Ok(r) = EntityRef::parse(&format!("{part}/{}", path.join("/"))) else {
            return Ok(None);
        };
        let path = r.in_assembly().path;
        let model = s.model(&part, &crate::doc::assembly::Rev::Working)?;
        match model.occurrences.iter().find(|o| o.path == path) {
            Some(o) => (o.part.clone(), o.pose),
            None => return Ok(None),
        }
    } else if path.is_empty() {
        (part, Rigid::IDENTITY)
    } else {
        return Ok(None);
    };
    let built = s.rebuilt(&leaf)?;
    let Some((_, Ok(out))) = built.features.iter().find(|(id, _)| *id == sketch) else {
        return Ok(None);
    };
    let Some(sk) = out.sketch() else {
        return Ok(None);
    };
    Ok(match sk.sketch.entities.get(&entity).map(|e| &e.geometry) {
        Some(crate::doc::sketch::Geometry::Point { m }) => {
            Some(pose.apply_point(sk.frame.apply_point(Point3::new(m[0], m[1], 0.0))))
        }
        _ => None,
    })
}

/// A datum's flat geometry, placed, what it is, and a coordinate system's
/// frame (it measures against another reference as its origin); `None`
/// for a reference that names no datum. A sketch point is a point,
/// measured as a datum point is.
fn datum_flat(s: &mut Session, reference: &str) -> Result<Option<Side>> {
    use crate::geometry::Geom;
    if let Some(p) = sketch_point(s, reference)? {
        return Ok(Some((Flat::Point(p), "sketch point", None)));
    }
    Ok(
        crate::geometry::locate(s, reference)?.map(|d| match d.geom {
            Geom::Plane(p) if d.system => (
                Flat::Point(p.frame.origin()),
                "coordinate system",
                Some(p.frame),
            ),
            Geom::Plane(p) => (
                Flat::Plane(p.frame.origin(), p.frame.z().get()),
                "datum plane",
                None,
            ),
            Geom::Axis(l) => (Flat::Line(l.origin, l.dir.get()), "datum axis", None),
            Geom::Point(q) => (Flat::Point(q), "datum point", None),
            Geom::Curve(_) => unreachable!("a datum is no curve"),
        }),
    )
}

/// A body entity a datum is measured against, as flat geometry: a vertex,
/// a straight edge or a planar face. Anything else (a curved face or
/// edge, a whole body) is `invalid_param` with `reason: datum_against_body`.
fn body_flat(l: &[Located], reference: &str) -> Result<Flat> {
    use ryukei::geom::{Curve, Surface};
    let refuse = || {
        Error::new(
            Code::InvalidParam,
            format!(
                "{reference} is measured against a datum only as a vertex, a straight edge or a planar face"
            ),
        )
        .with("reason", "datum_against_body")
        .with("entity", reference)
    };
    let [x] = l else {
        return Err(refuse());
    };
    let body = &x.built.body;
    let p = |q: Point3| x.pose.apply_point(q);
    let v = |d: ryukei::geom::Vector3| x.pose.apply_vector(d);
    match x.entity {
        Entity::Vertex(id) => Ok(Flat::Point(p(body
            .vertex(id)
            .expect("a live vertex")
            .point))),
        Entity::Edge(id) => {
            let e = body.edge(id).expect("a live edge");
            match body.curve(e.curve) {
                Some(Curve::Line(_)) => {
                    let a = body.vertex(e.start).expect("a live vertex").point;
                    let b = body.vertex(e.end).expect("a live vertex").point;
                    let d = (b - a).normalize().ok_or_else(refuse)?.get();
                    Ok(Flat::Line(p(a), v(d)))
                }
                _ => Err(refuse()),
            }
        }
        Entity::Face(id) => {
            let f = body.face(id).expect("a live face");
            match body.surface(f.surface) {
                Some(Surface::Plane(pl)) => {
                    let n = pl.frame().z().get();
                    let n = if f.sense == ryukei::topo::Sense::Reversed {
                        -n
                    } else {
                        n
                    };
                    Ok(Flat::Plane(p(pl.frame().origin()), v(n)))
                }
                _ => Err(refuse()),
            }
        }
        Entity::Body => Err(refuse()),
    }
}

/// The distance between two flat sides in closed form, and their nearest
/// points.
fn flat_distance(a: Flat, b: Flat) -> (f64, [Point3; 2]) {
    use Flat::*;
    use ryukei::tol::ANGULAR_RESOLUTION;
    let foot_line = |q: Point3, o: Point3, d: ryukei::geom::Vector3| o + d * (q - o).dot(d);
    let foot_plane = |q: Point3, o: Point3, n: ryukei::geom::Vector3| q - n * (q - o).dot(n);
    let pair = |p: Point3, q: Point3| ((q - p).length(), [p, q]);
    match (a, b) {
        (Point(p), Point(q)) => pair(p, q),
        (Point(p), Line(o, d)) => pair(p, foot_line(p, o, d)),
        (Line(o, d), Point(p)) => pair(foot_line(p, o, d), p),
        (Point(p), Plane(o, n)) => pair(p, foot_plane(p, o, n)),
        (Plane(o, n), Point(p)) => pair(foot_plane(p, o, n), p),
        (Line(o1, d1), Line(o2, d2)) => {
            let c = d1.cross(d2);
            if c.length() <= ANGULAR_RESOLUTION {
                return pair(o1, foot_line(o1, o2, d2));
            }
            let w = o1 - o2;
            let (bb, dd, ee) = (d1.dot(d2), d1.dot(w), d2.dot(w));
            let den = 1.0 - bb * bb;
            let s = (bb * ee - dd) / den;
            let t = (ee - bb * dd) / den;
            pair(o1 + d1 * s, o2 + d2 * t)
        }
        (Line(o, d), Plane(q, n)) | (Plane(q, n), Line(o, d)) => {
            let along = d.dot(n);
            let swap = matches!(a, Plane(..));
            let (x, y) = if along.abs() <= ANGULAR_RESOLUTION {
                (o, foot_plane(o, q, n))
            } else {
                let m = o + d * ((q - o).dot(n) / along);
                (m, m)
            };
            if swap {
                ((y - x).length(), [y, x])
            } else {
                ((y - x).length(), [x, y])
            }
        }
        (Plane(o1, n1), Plane(o2, n2)) => {
            if n1.cross(n2).length() <= ANGULAR_RESOLUTION {
                pair(o1, foot_plane(o1, o2, n2))
            } else {
                // They meet: a point of the first on the second.
                let q = foot_plane(o1, o2, n2);
                let m = foot_plane(q, o1, n1);
                let m = foot_plane(m, o2, n2);
                (0.0, [m, m])
            }
        }
    }
}

/// The angle between two flat sides that have directions, exact from
/// them: between lines, between normals, and from a line to a plane.
fn flat_angle(a: Flat, b: Flat) -> Option<f64> {
    use Flat::*;
    let ang = |u: ryukei::geom::Vector3, v: ryukei::geom::Vector3| {
        ryukei::math::acos(u.dot(v).clamp(-1.0, 1.0))
    };
    match (a, b) {
        (Line(_, d1), Line(_, d2)) => Some(ang(d1, d2)),
        (Plane(_, n1), Plane(_, n2)) => Some(ang(n1, n2)),
        (Line(_, d), Plane(_, n)) | (Plane(_, n), Line(_, d)) => {
            Some((core::f64::consts::FRAC_PI_2 - ang(d, n)).abs())
        }
        _ => None,
    }
}

fn flat_report(f: Flat, unit: Unit) -> Value {
    let dir = |v: ryukei::geom::Vector3| json!([v.x, v.y, v.z]);
    match f {
        Flat::Point(p) => json!({"origin": point(p, unit)}),
        Flat::Line(o, d) => json!({"origin": point(o, unit), "direction": dir(d)}),
        Flat::Plane(o, n) => json!({"origin": point(o, unit), "normal": dir(n)}),
    }
}

/// `measure` where a reference names a datum: one gives its geometry; two
/// give the distance and angle in closed form. `None` when neither does.
fn datum_measure(s: &mut Session, refs: &[&str], unit: Unit) -> Result<Option<Value>> {
    let sides: Vec<Option<Side>> = refs
        .iter()
        .map(|r| datum_flat(s, r))
        .collect::<Result<_>>()?;
    if sides.iter().all(Option::is_none) {
        return Ok(None);
    }
    let mut flats = Vec::new();
    for (r, side) in refs.iter().zip(sides) {
        match side {
            Some(f) => flats.push(f),
            None => {
                let l = locate(s, r)?;
                let kind = l.first().map_or("entity", |x| x.kind);
                flats.push((body_flat(&l, r)?, kind, None));
            }
        }
    }
    Ok(Some(match flats.as_slice() {
        [(f, kind, frame)] => {
            let mut v = match frame {
                Some(fr) => {
                    let u = |u: UnitVector3| {
                        let u = u.get();
                        json!([u.x, u.y, u.z])
                    };
                    json!({"origin": point(fr.origin(), unit), "x": u(fr.x()),
                           "y": u(fr.y()), "z": u(fr.z())})
                }
                None => flat_report(*f, unit),
            };
            v["entity"] = json!(refs[0]);
            v["kind"] = json!(kind);
            v
        }
        [(a, ka, _), (b, kb, _)] => {
            let (d, points) = flat_distance(*a, *b);
            let mut v = json!({
                "entities": refs,
                "kinds": [ka, kb],
                "distance": value(Measured::Exact(d), Kind::Length, unit),
                "points": [point(points[0], unit), point(points[1], unit)],
            });
            if let Some(an) = flat_angle(*a, *b) {
                v["angle"] = value(Measured::Exact(an), Kind::Angle, unit);
                v["supplement"] = value(
                    Measured::Exact(core::f64::consts::PI - an),
                    Kind::Angle,
                    unit,
                );
            }
            v
        }
        _ => unreachable!("one or two"),
    }))
}

/// The path or helix `reference` names (`<part>/<feature>`), built;
/// `None` for anything else.
fn path_of(s: &mut Session, reference: &str) -> Result<Option<Arc<crate::path::Made>>> {
    let Some((part, rest)) = reference.split_once('/') else {
        return Ok(None);
    };
    let (Ok(part), Ok(f)) = (Id::parse(part, "part"), Id::parse(rest, "feature")) else {
        return Ok(None);
    };
    let Some(p) = s.project().parts.get(&part) else {
        return Ok(None);
    };
    if !matches!(
        p.features.get(&f),
        Some(Ok(crate::doc::files::Feature::Path(_)))
    ) {
        return Ok(None);
    }
    let built = s.rebuilt(&part)?;
    match built.features.iter().find(|(id, _)| *id == f) {
        Some((_, Ok(crate::rebuild::Output::Path(m)))) => Ok(Some(Arc::clone(m))),
        Some((_, Err(e))) => Err(Error::new(
            Code::DependencyFailed,
            format!("{reference} names a path that failed to rebuild"),
        )
        .with("entity", reference)
        .with("cause", e.code)),
        _ => Ok(None),
    }
}

/// `measure` of a path or helix: alone, its length (certified), whether
/// it closes, its ends, and a helix's numbers. With another reference it
/// is `invalid_param` (`reason: path_against_entity`). `None` when no
/// reference names one.
fn path_measure(s: &mut Session, refs: &[&str], unit: Unit) -> Result<Option<Value>> {
    let mut found = Vec::new();
    for r in refs {
        found.push(path_of(s, r)?);
    }
    let Some(k) = found.iter().position(Option::is_some) else {
        return Ok(None);
    };
    if refs.len() > 1 {
        return Err(Error::new(
            Code::InvalidParam,
            format!(
                "{} is a path: measure its length alone; distances and angles to it are a datum's along it",
                refs[k]
            ),
        )
        .with("reason", "path_against_entity")
        .with("entity", refs[k]));
    }
    let m = found.swap_remove(k).expect("found");
    let first = &m.pieces[0];
    let last = &m.pieces[m.pieces.len() - 1];
    let mut v = json!({
        "entity": refs[0],
        "kind": m.kind(),
        "length": value(m.length, Kind::Length, unit),
        "closed": m.closed,
        "segments": m.pieces.len(),
        "start": point(first.curve.point(first.range[0]), unit),
        "end": point(last.curve.point(last.range[1]), unit),
    });
    if let Some(h) = &m.helix {
        let len = |x: f64| value(Measured::Exact(x), Kind::Length, unit);
        v["radius"] = len(h.radius);
        v["pitch"] = len(h.pitch);
        v["height"] = len(h.height);
        v["turns"] = json!(h.turns);
        v["hand"] = json!(h.hand.as_str());
        v["taper"] = value(Measured::Exact(h.taper), Kind::Angle, unit);
        v["deviation"] = len(h.deviation);
    }
    Ok(Some(v))
}

/// `measure` (design 1087): picks resolved, the mode's measure (auto's
/// rule naming what it gave), then the frame's components, the spec, the
/// text's unit and precision. See `rules` and `modes`.
pub fn run(
    session: &mut Session,
    args: &crate::proto::MeasureArgs,
    camera: Option<&crate::view::Camera>,
) -> Result<Value> {
    if !args.entities.is_empty() && !args.picks.is_empty() {
        return Err(Error::new(Code::Usage, "give picks or entities, not both"));
    }
    let raw: Vec<Value> = if args.picks.is_empty() {
        args.entities.iter().map(|e| json!(e)).collect()
    } else {
        args.picks.clone()
    };
    if raw.is_empty() || raw.len() > 8 {
        return Err(Error::new(
            Code::InvalidParam,
            format!("measure takes 1 to 8 picks, not {}", raw.len()),
        ));
    }
    let picks: Vec<pick::Pick> = raw.iter().map(pick::Pick::parse).collect::<Result<_>>()?;
    let (commit, s) = session.at(args.rev.as_deref())?;
    if let Some(p) = args.precision.filter(|p| *p > MAX_PRECISION) {
        return Err(Error::new(
            Code::InvalidParam,
            format!("precision {p}: at most {MAX_PRECISION} decimals"),
        )
        .with("precision", p));
    }
    let default = s.project().manifest.default_unit;
    let unit = match &args.unit {
        Some(u) => Unit::parse(u)
            .ok_or_else(|| Error::new(Code::InvalidParam, format!("unknown unit {u:?}")))?,
        None => s.project().manifest.default_unit,
    };
    let plain: Option<Vec<String>> = picks
        .iter()
        .map(|p| match p {
            pick::Pick::Ref(r) => Some(r.clone()),
            _ => None,
        })
        .collect();
    let mode = modes::Mode::parse(args.mode.as_deref())?;
    // A field body (ryufield 1.B): its volume and area, nothing else.
    for p in &picks {
        let pick::Pick::Ref(r) = p else { continue };
        let Some((_, fid, b)) = crate::field::of_ref(s, r)? else {
            continue;
        };
        if picks.len() > 1 || mode != modes::Mode::Auto {
            return Err(Error::new(
                Code::InvalidParam,
                format!("{r}: a field body has no faces, edges or vertices: measure its volume"),
            )
            .with("entity", r));
        }
        let job = s.job().clone();
        let m = crate::field::mass(&fid, &b, 1.0, &job)?;
        let mut v = json!({"entity": r, "kind": "field", "rule": "body",
                           "volume": value(m.volume, Kind::Volume, unit),
                           "area": value(m.area, Kind::Area, unit),
                           "mode": mode.name()});
        if let Some(c) = commit {
            v["commit"] = json!(c);
        }
        v["unit"] = json!(unit.as_str());
        doubt(&mut v, r, true);
        if let Some(p) = args.precision {
            restyle(&mut v, unit, p as usize);
        }
        return Ok(v);
    }
    let (onto_dir, onto_spec) = match onto(s, args.onto.as_ref(), camera)? {
        Some((d, v)) => (Some(d), Some(v)),
        None => (None, None),
    };
    let mut spec = serde_json::Map::new();
    spec.insert(
        "picks".into(),
        Value::Array(picks.iter().map(pick::Pick::to_json).collect()),
    );
    if mode != modes::Mode::Auto {
        spec.insert("mode".into(), json!(mode.name()));
    }
    if let Some(o) = onto_spec {
        spec.insert("onto".into(), o);
    }
    if args.in_plane {
        spec.insert("in_plane".into(), json!(true));
    }
    if let Some(f) = &args.frame {
        spec.insert("frame".into(), json!(f));
    }
    if let Some(u) = &args.unit {
        spec.insert("unit".into(), json!(u));
    }
    if let Some(p) = args.precision {
        spec.insert("precision".into(), json!(p));
    }
    let resolve = |s: &mut Session| -> Result<Vec<pick::Resolved>> {
        // Free points' quantities read in the project's default unit:
        // `unit` is the text's only.
        picks
            .iter()
            .map(|p| pick::resolve(s, p, default, args.preview))
            .collect()
    };
    let mut v = match (mode, plain) {
        (modes::Mode::Auto, Some(refs)) if refs.len() <= 2 => {
            let mut v = legacy(s, &refs, unit, args.preview)?;
            // A hole, a path or a datum answered as itself: no picks to
            // resolve.
            let own = rules::own(&v);
            let resolved = if own { Vec::new() } else { resolve(s)? };
            rules::annotate(&mut v, &resolved, unit);
            v
        }
        (modes::Mode::Auto, _) => rules::points(&resolve(s)?, unit, args.preview)?,
        _ => {
            let opts = modes::Opts {
                unit,
                preview: args.preview,
                onto: onto_dir,
                in_plane: args.in_plane,
            };
            modes::measure(&resolve(s)?, mode, &opts)?
        }
    };
    let axes = frame::resolve(
        s,
        args.frame.as_deref(),
        picks
            .iter()
            .find_map(|p| p.reference())
            .and_then(|r| r.split('/').next()),
    )?;
    add_components(&mut v, &axes, unit);
    add_coordinates(&mut v, &axes, unit);
    v["mode"] = json!(mode.name());
    if let Some(c) = commit {
        v["commit"] = json!(c);
    }
    v["unit"] = json!(unit.as_str());
    v["spec"] = Value::Object(spec);
    if let Some(p) = args.precision {
        restyle(&mut v, unit, p as usize);
    }
    Ok(v)
}

/// Projected's direction (placed, unit) and how the spec records it:
/// `x`, `y`, `z`; `screen` (the caller's view direction, recorded as
/// `{direction, from: "screen"}`); a reference with a direction (a straight
/// edge's, a datum axis's, a planar face's normal); or `{direction}`.
fn onto(
    s: &mut Session,
    v: Option<&Value>,
    camera: Option<&crate::view::Camera>,
) -> Result<Option<(Vector3, Value)>> {
    let Some(v) = v else { return Ok(None) };
    let bad = |why: &str| Error::new(Code::InvalidParam, format!("onto: {why}")).with("onto", v);
    let unit = |d: [f64; 3]| Vector3::new(d[0], d[1], d[2]).normalize().map(|u| u.get());
    let dir = match v {
        Value::String(t) if t == "x" => Vector3::new(1.0, 0.0, 0.0),
        Value::String(t) if t == "y" => Vector3::new(0.0, 1.0, 0.0),
        Value::String(t) if t == "z" => Vector3::new(0.0, 0.0, 1.0),
        Value::String(t) if t == "screen" => {
            let c = camera.ok_or_else(|| bad("screen needs a participant with a camera"))?;
            let (_, _, f) = c.basis();
            let d = unit(f).ok_or_else(|| bad("the camera has no direction"))?;
            return Ok(Some((
                d,
                json!({"direction": [d.x, d.y, d.z], "from": "screen"}),
            )));
        }
        Value::String(r) => direction_of(s, r)?.ok_or_else(|| {
            bad("give an axis, the screen, or a straight edge, datum axis or planar face")
        })?,
        Value::Object(m) => {
            let d: [f64; 3] =
                serde_json::from_value(m.get("direction").cloned().unwrap_or_default())
                    .map_err(|_| bad("{direction: [x, y, z]}"))?;
            unit(d).ok_or_else(|| bad("a direction, not zero"))?
        }
        _ => return Err(bad("x, y, z, screen, a reference or {direction}")),
    };
    Ok(Some((dir, v.clone())))
}

/// A reference's direction: a straight edge's, a datum axis's, a planar
/// face's or datum plane's normal, placed.
fn direction_of(s: &mut Session, r: &str) -> Result<Option<Vector3>> {
    if let Some(d) = crate::geometry::locate(s, r)? {
        return Ok(match d.geom {
            crate::geometry::Geom::Axis(l) => Some(l.dir.get()),
            crate::geometry::Geom::Plane(p) => Some(p.frame.z().get()),
            _ => None,
        });
    }
    let located = locate(s, r)?;
    let [l] = located.as_slice() else {
        return Ok(None);
    };
    Ok(match kernel::properties(&l.built.body, l.entity) {
        Ok(Properties::Edge {
            shape: EdgeShape::Line { direction },
            ..
        }) => Some(l.pose.apply_unit(direction).get()),
        Ok(Properties::Face {
            shape: FaceShape::Plane { normal, .. },
            ..
        }) => Some(l.pose.apply_unit(normal).get()),
        _ => None,
    })
}

/// `coordinates: {x, y, z}` of an answer's one point in a coordinate
/// system: a vertex's or free point's `point`, or a datum point's or a
/// sketch point's `origin`. Nothing for two points, or for a frame with no origin.
fn add_coordinates(v: &mut Value, axes: &frame::Axes, unit: Unit) {
    let Some(o) = axes.1 else { return };
    if v.get("points").is_some() {
        return;
    }
    let at = if v["point"]["m"].is_array() {
        &v["point"]["m"]
    } else if v["kind"] == "datum point" || v["kind"] == "sketch point" {
        &v["origin"]["m"]
    } else {
        return;
    };
    let Some(p) = (|| {
        let m = at.as_array()?;
        Some(Point3::new(m[0].as_f64()?, m[1].as_f64()?, m[2].as_f64()?))
    })() else {
        return;
    };
    let w = p - o;
    let c = |k: usize| value(Measured::Exact(w.dot(axes.0[k])), Kind::Length, unit);
    v["coordinates"] = json!({"x": c(0), "y": c(1), "z": c(2)});
}

/// `components: {dx, dy, dz}` of the answer's two points in `axes`, each
/// with the distance's exactness or bound.
fn add_components(v: &mut Value, axes: &frame::Axes, unit: Unit) {
    let pt = |p: &Value| -> Option<Point3> {
        let m = p["m"].as_array()?;
        Some(Point3::new(m[0].as_f64()?, m[1].as_f64()?, m[2].as_f64()?))
    };
    let (Some(a), Some(b)) = (
        v["points"].get(0).and_then(pt),
        v["points"].get(1).and_then(pt),
    ) else {
        return;
    };
    let bound = v["distance"]["bound_m"].as_f64();
    let w = b - a;
    let comp = |k: usize| {
        let x = w.dot(axes.0[k]);
        value(
            match bound {
                Some(bd) => Measured::Bounded {
                    value: x,
                    bound: bd,
                },
                None => Measured::Exact(x),
            },
            Kind::Length,
            unit,
        )
    };
    v["components"] = json!({"dx": comp(0), "dy": comp(1), "dz": comp(2)});
}

/// Every value's text again at `decimals` decimals in `unit`: lengths,
/// areas, volumes and angles (`m`, `m2`, `m3`, `rad`) and points. The SI
/// numbers are never touched.
fn restyle(v: &mut Value, unit: Unit, decimals: usize) {
    match v {
        Value::Object(m) => {
            let fmt = |x: f64| format!("{x:.decimals$}");
            for (key, kind) in [
                ("m", Kind::Length),
                ("m2", Kind::Area),
                ("m3", Kind::Volume),
                ("rad", Kind::Angle),
            ] {
                match m.get(key) {
                    Some(Value::Number(n)) if m.contains_key("value") => {
                        let (f, u) = kind.shown(unit);
                        let x = n.as_f64().unwrap_or_default() / f;
                        m.insert("value".into(), json!(format!("{} {u}", fmt(x))));
                    }
                    Some(Value::Array(a)) if key == "m" && a.len() == 3 => {
                        let (f, u) = Kind::Length.shown(unit);
                        let c: Vec<String> = a
                            .iter()
                            .map(|x| format!("{} {u}", fmt(x.as_f64().unwrap_or_default() / f)))
                            .collect();
                        m.insert(
                            "value".into(),
                            json!(format!("({}, {}, {})", c[0], c[1], c[2])),
                        );
                    }
                    _ => {}
                }
            }
            for (k, x) in m.iter_mut() {
                if k != "spec" {
                    restyle(x, unit, decimals);
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| restyle(x, unit, decimals)),
        _ => {}
    }
}

/// The most decimals `precision` gives: past f64's own.
const MAX_PRECISION: u32 = 17;

/// A pick as the CLI writes it: `REF`, `REF@centre`, `REF@q1`,
/// `REF@x,y,z`, `EDGE^FACE`, `@x,y,z`.
pub fn pick_text(p: &Value) -> String {
    if let Some(r) = p.as_str() {
        return r.to_owned();
    }
    let pt = |q: &Value| {
        q.as_array()
            .map(|a| {
                a.iter()
                    .map(|x| x.as_str().map_or_else(|| x.to_string(), str::to_owned))
                    .collect::<Vec<_>>()
                    .join(",")
            })
            .unwrap_or_default()
    };
    if let Some(m) = p["intersection"].as_array() {
        let r = |k: usize| m.get(k).and_then(Value::as_str).unwrap_or("");
        return format!("{}^{}", r(0), r(1));
    }
    if p.get("ref").is_none() {
        return format!("@{}", pt(&p["point"]));
    }
    let r = p["ref"].as_str().unwrap_or("");
    match p["at"].as_str() {
        Some("quadrant") => format!("{r}@q{}", p["n"]),
        Some("point") => format!("{r}@{}", pt(&p["point"])),
        Some(at) => format!("{r}@{at}"),
        None => r.to_owned(),
    }
}

/// The CLI line for a spec: `ryucad measure` and its picks, then its
/// options.
pub fn command(spec: &Value) -> String {
    let mut out = vec!["ryucad measure".to_owned()];
    out.extend(
        spec["picks"]
            .as_array()
            .into_iter()
            .flatten()
            .map(pick_text),
    );
    for (k, flag) in [
        ("mode", "--mode"),
        ("onto", "--onto"),
        ("frame", "--frame"),
        ("unit", "--unit"),
        ("precision", "--precision"),
    ] {
        match &spec[k] {
            Value::Null => {}
            Value::String(s) => out.push(format!("{flag} {s}")),
            Value::Object(o) if o.get("from").and_then(Value::as_str) == Some("screen") => {
                out.push(format!("{flag} screen"))
            }
            v => out.push(format!("{flag} {v}")),
        }
    }
    if spec["in_plane"] == true {
        out.push("--in-plane".into());
    }
    out.join(" ")
}

/// Today's `measure` over plain references (one or two), unchanged: holes,
/// paths, datums, properties, the distance, angle and centres.
fn legacy(s: &mut Session, entities: &[String], unit: Unit, preview: bool) -> Result<Value> {
    if entities.is_empty() || entities.len() > 2 {
        return Err(Error::new(
            Code::InvalidParam,
            format!("measure takes one entity or two, not {}", entities.len()),
        ));
    }
    let refs: Vec<&str> = entities.iter().map(String::as_str).collect();
    // A hole's reference, alone, is measured as its row.
    if let [one] = refs.as_slice()
        && let Some(pid) = crate::holes::is_ref(s, one)
    {
        let holes = crate::holes::list(s, &pid, None)?;
        let row = holes.by_ref(one).ok_or_else(|| {
            Error::new(Code::NotFound, format!("{pid} has no hole {one}")).with("ref", *one)
        })?;
        return Ok(json!({"entity": one, "kind": "hole", "hole": row.to_json(unit)}));
    }
    if let Some(v) = path_measure(s, &refs, unit)? {
        return Ok(v);
    }
    if let Some(v) = datum_measure(s, &refs, unit)? {
        return Ok(v);
    }
    let located: Vec<Vec<Located>> = refs.iter().map(|r| locate(s, r)).collect::<Result<_>>()?;
    let mut v = match located.as_slice() {
        [one] => {
            let kind = one[0].kind;
            let mut v = if one.len() == 1 {
                properties(&one[0], unit).map_err(|e| e.with("entities", &refs))?
            } else {
                // Several solids: their volumes and areas together; a
                // sheet adds its area and no volume.
                let mut vols = Vec::new();
                let mut areas = Vec::new();
                let mut sheets = 0usize;
                let mut references = 0usize;
                for l in one {
                    match kernel::properties(&l.built.body, Entity::Body)
                        .map_err(|e| failed(e, &refs))?
                    {
                        Properties::Body { volume, area } => {
                            vols.push(volume);
                            areas.push(area);
                        }
                        // A sheet, or a reference, holds no volume: its
                        // area counts.
                        Properties::Sheet { area } => {
                            areas.push(area);
                            if l.built.reference {
                                references += 1;
                            } else {
                                sheets += 1;
                            }
                        }
                        _ => unreachable!("a body's properties"),
                    }
                }
                let mut v = json!({"area": value(sum(areas), Kind::Area, unit)});
                if !vols.is_empty() {
                    v["volume"] = value(sum(vols), Kind::Volume, unit);
                }
                if sheets > 0 {
                    v["sheets"] = json!(sheets);
                }
                if references > 0 {
                    v["references"] = json!(references);
                }
                v
            };
            v["entity"] = json!(refs[0]);
            v["kind"] = json!(kind);
            v["solids"] = json!(one.len());
            doubt(&mut v, refs[0], false);
            v
        }
        [a, b] => {
            let d = distance(a, b, &refs, preview)?;
            let mut v = json!({
                "entities": refs,
                "kinds": [a[0].kind, b[0].kind],
                "distance": value(d.distance, Kind::Length, unit),
                "points": [point(d.points[0], unit), point(d.points[1], unit)],
            });
            if let ([x], [y]) = (a.as_slice(), b.as_slice())
                && let Ok(an) = kernel::angle(
                    (&x.built.body, x.entity, &x.pose),
                    (&y.built.body, y.entity, &y.pose),
                )
            {
                v["angle"] = value(an.angle, Kind::Angle, unit);
                v["supplement"] = value(an.supplement, Kind::Angle, unit);
            }
            // Two holes' edges or bores: how far apart their centres are.
            if let ([x], [y]) = (a.as_slice(), b.as_slice())
                && let (Some(ca), Some(cb)) = (centre_of(x), centre_of(y))
            {
                v["centres"] = centres(ca, cb, d.points, unit);
            }
            v
        }
        _ => unreachable!("one or two"),
    };
    // A face of a hole says which.
    if let [one] = refs.as_slice()
        && v["kind"] == "face"
        && let Ok(r) = crate::entity::EntityRef::parse(one)
        && let Some(note) = crate::holes::face_note(s, &r.part, r.feature.as_str(), &r.name)
    {
        v["hole"] = note["hole"].clone();
        if let Some(all) = note.get("holes") {
            v["holes"] = all.clone();
        }
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::number;

    /// #2459: a kernel refusal says its true reason, with the number or
    /// the face an agent needs.
    #[test]
    fn a_measure_its_mesh_refused_says_why() {
        use ryukei::MeasureError as M;
        let face = ryukei::name::Name::from_u128(7);
        let kind = ryukei::mesh::MeshFaultKind::BadDomain;
        let e = super::failed(M::FaceUnmeshed { face, kind }.into(), &["p/s"]);
        assert_eq!(e.details["reason"], "face_unmeshed");
        assert_eq!(e.details["face"], face.to_string());
        assert!(e.message.contains("they may cross"), "{}", e.message);
        let e = super::failed(M::MeshTooLarge { triangles: 9 }.into(), &["p/s"]);
        assert_eq!(e.details["reason"], "mesh_too_large");
        assert_eq!(e.details["triangles"], 9);
        assert!(e.message.contains("9 triangles"), "{}", e.message);
    }

    #[test]
    fn every_length_gets_its_sibling_in_the_unit() {
        use super::with_units;
        use crate::units::Unit;
        let mut v = json!({
            "radius": 0.03, "length_m": 0.0125, "m": [0.005, 0.007],
            "bounds": {"min": [0.0, -0.01, 0.0], "max": [0.03, 0.03, 0.04]},
            "already": {"m": 0.002, "value": "2 mm"},
            "kept": {"depth_m": 0.004, "depth": "keep me"},
            "rows": [{"drill": 0.005, "thread": null}],
            "name": "radius", "interval": [0.0, 1.0],
            "polyline": [[0.0, 0.0, 0.0], [0.001, 0.0, 0.0]],
            "points_m": [[0.0, 0.0, 0.0], [0.001, 0.0, 0.0]],
        });
        with_units(
            &mut v,
            Unit::Mm,
            &["radius", "min", "max", "drill", "thread"],
        );
        assert_eq!(v["radius_value"], "30 mm");
        assert_eq!(v["length"], "12.5 mm");
        assert_eq!(v["value"], "(5 mm, 7 mm)");
        assert_eq!(v["bounds"]["min_value"], "(0 mm, -10 mm, 0 mm)");
        assert_eq!(v["bounds"]["max_value"], "(30 mm, 30 mm, 40 mm)");
        assert_eq!(v["rows"][0]["drill_value"], "5 mm");
        // A list of points (a polyline's `points_m`, a mark's `xy_m`) gets
        // a list of point texts.
        assert_eq!(
            v["points"],
            json!(["(0 mm, 0 mm, 0 mm)", "(1 mm, 0 mm, 0 mm)"])
        );
        // Never over a sibling already there, never for null, never for
        // what isn't listed, never for a plain list of lists.
        assert_eq!(v["already"]["value"], "2 mm");
        assert_eq!(v["kept"]["depth"], "keep me");
        assert!(v["rows"][0].get("thread_value").is_none());
        assert!(v.get("interval_value").is_none() && v.get("polyline_value").is_none());
        assert!(v.get("name_value").is_none());
        // The metres stay.
        assert_eq!(v["radius"], 0.03);
        assert_eq!(v["length_m"], 0.0125);
        let mut inch = json!({"radius": 0.0254});
        with_units(&mut inch, Unit::In, &["radius"]);
        assert_eq!(inch["radius_value"], "1 in");
    }
    use crate::assembly::tests::{place_in, project};
    use crate::error::Code;
    use crate::testing::{call, fresh};
    use serde_json::{Value, json};

    /// A part `p` with a box `b` 1 × 2 × 3 mm, and its faces' names.
    fn boxed() -> (tempfile::TempDir, crate::session::Session, Value) {
        let (dir, mut s) = fresh();
        call(&mut s, "part.create", json!({"part": "p"})).unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "box", "id": "b", "params": {"x": 1, "y": 2, "z": 3}}),
        )
        .unwrap();
        let body = call(&mut s, "inspect", json!({"part": "p"})).unwrap()["bodies"][0].clone();
        (dir, s, body)
    }

    #[test]
    fn one_pick_names_its_rule_and_a_circle_its_diameter() {
        let (_dir, mut s, _) = boxed();
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "cylinder", "id": "c",
            "params": {"radius": 3, "height": 8}, "placement": {"origin": [10, 0, 0]}}),
        )
        .unwrap();
        let v = call(&mut s, "inspect", json!({"part": "p", "feature": "c"})).unwrap();
        let rim = v["bodies"][0]["edges"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["curve"]["type"] == "circle")
            .map(|e| format!("p/c/{}", e["name"].as_str().unwrap()))
            .unwrap();
        let r = call(&mut s, "measure", json!({"picks": [rim]})).unwrap();
        assert_eq!(
            (r["rule"].as_str(), r["mode"].as_str()),
            (Some("circle"), Some("auto")),
            "{r}"
        );
        assert_eq!(r["diameter"]["value"], "6 mm");
        assert_eq!(r["radius"]["value"], "3 mm");
        assert_eq!(r["centre"]["m"], json!([0.01, 0.0, 0.0]));
        // A free point alone is a point.
        let r = call(
            &mut s,
            "measure",
            json!({"picks": [{"point": ["1 mm", "2 mm", 0]}]}),
        )
        .unwrap();
        assert_eq!(
            (r["rule"].as_str(), &r["point"]["value"]),
            (Some("point"), &json!("(1 mm, 2 mm, 0 mm)"))
        );
        // `entities` still answers as it did, with its rule.
        let r = call(&mut s, "measure", json!({"entities": ["p/b"]})).unwrap();
        assert_eq!(
            (r["rule"].as_str(), &r["volume"]["value"]),
            (Some("body"), &json!("6 mm^3"))
        );
        // Nine picks are too many.
        let picks: Vec<String> = (0..9).map(|_| "p/b".to_owned()).collect();
        assert_eq!(
            call(&mut s, "measure", json!({"picks": picks}))
                .unwrap_err()
                .code,
            Code::InvalidParam
        );
    }

    #[test]
    fn two_picks_name_their_rule_parallel_planes_first() {
        let (_dir, mut s, body) = boxed();
        // The box's two 6 mm² faces, 1 mm apart: parallel planes.
        let (a, b) = big_pair(&mut s, &body);
        let r = call(&mut s, "measure", json!({"picks": [a, b]})).unwrap();
        assert_eq!(r["rule"], "parallel_planes", "{r}");
        assert_eq!(r["normal_distance"]["value"], "1 mm");
        assert_eq!(r["normal_distance"]["exact"], true);
        assert_eq!(
            r["distance"]["value"], "1 mm",
            "the minimum still means the minimum"
        );
        // Two vertices: points.
        let v = vertex_refs(&body);
        let r = call(&mut s, "measure", json!({"picks": [v[0], v[1]]})).unwrap();
        assert_eq!(r["rule"], "points");
        // Two free points and a third: a chain, its sum.
        let r = call(
            &mut s,
            "measure",
            json!({"picks": [
            {"point": [0, 0, 0]}, {"point": ["3 mm", 0, 0]}, {"point": ["3 mm", "4 mm", 0]}]}),
        )
        .unwrap();
        assert_eq!(r["rule"], "chain");
        assert_eq!(r["segments"].as_array().unwrap().len(), 2);
        assert_eq!(r["total"]["value"], "7 mm");
        // A point and a face: the least distance.
        let r = call(
            &mut s,
            "measure",
            json!({"picks": [{"point": [0, 0, "10 mm"]}, a]}),
        )
        .unwrap();
        assert_eq!(r["rule"], "min");
        assert!(r["distance"]["m"].as_f64().unwrap() > 0.0);
        // Three picks that aren't all points are refused.
        let e = call(&mut s, "measure", json!({"picks": [a, b, v[0]]})).unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
    }

    /// The box's two 2 × 3 mm faces, a millimetre apart.
    fn big_pair(s: &mut crate::session::Session, body: &Value) -> (String, String) {
        let big: Vec<String> = body["faces"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| format!("p/b/{}", f["name"].as_str().unwrap()))
            .filter(|f| {
                let v = measure(s, std::slice::from_ref(f));
                (v["area"]["m2"].as_f64().unwrap() - 6e-6).abs() < 1e-12
            })
            .collect();
        (big[0].clone(), big[1].clone())
    }

    fn vertex_refs(body: &Value) -> Vec<String> {
        body["vertices"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| format!("p/b/{}", v["name"].as_str().unwrap()))
            .collect()
    }

    #[test]
    fn modes_min_max_and_the_arcs() {
        let (_dir, mut s, body) = boxed();
        let (a, b) = big_pair(&mut s, &body);
        let min = call(&mut s, "measure", json!({"picks": [a, b], "mode": "min"})).unwrap();
        assert_eq!(
            (min["mode"].as_str(), &min["distance"]["value"]),
            (Some("min"), &json!("1 mm"))
        );
        let max = call(&mut s, "measure", json!({"picks": [a, b], "mode": "max"})).unwrap();
        // The two 2×3 mm faces 1 mm apart: corner to far corner.
        let want = (1.0f64 + 4.0 + 9.0).sqrt() * 1e-3;
        assert!(
            (max["distance"]["m"].as_f64().unwrap() - want).abs() < 1e-12,
            "{max}"
        );
        assert_eq!(max["distance"]["exact"], true);
        // Two holes' rims: centre to centre, nearest and farthest on the circles.
        let (r1, r2) = two_rims(&mut s); // bores of radius 1 mm, 20 mm apart
        let c = call(
            &mut s,
            "measure",
            json!({"picks": [r1, r2], "mode": "centre"}),
        )
        .unwrap();
        assert_eq!(c["distance"]["value"], "20 mm");
        let lo = call(
            &mut s,
            "measure",
            json!({"picks": [r1, r2], "mode": "min_arc"}),
        )
        .unwrap();
        let hi = call(
            &mut s,
            "measure",
            json!({"picks": [r1, r2], "mode": "max_arc"}),
        )
        .unwrap();
        assert!(
            (lo["distance"]["m"].as_f64().unwrap() - 0.018).abs() < 1e-9,
            "{lo}"
        );
        assert!(
            (hi["distance"]["m"].as_f64().unwrap() - 0.022).abs() < 1e-9,
            "{hi}"
        );
        // A face isn't an arc; a mode needs two picks.
        assert_eq!(
            call(
                &mut s,
                "measure",
                json!({"picks": [a, b], "mode": "min_arc"})
            )
            .unwrap_err()
            .code,
            Code::InvalidParam
        );
        assert_eq!(
            call(&mut s, "measure", json!({"picks": [a], "mode": "max"}))
                .unwrap_err()
                .code,
            Code::InvalidParam
        );
        assert_eq!(
            call(
                &mut s,
                "measure",
                json!({"picks": [a, b], "mode": "widest"})
            )
            .unwrap_err()
            .code,
            Code::InvalidParam
        );
    }

    /// Part `q`: a 40 × 20 × 5 mm plate with two bores of radius 1 mm,
    /// 20 mm apart, and their top rims.
    fn two_rims(s: &mut crate::session::Session) -> (String, String) {
        call(s, "part.create", json!({"part": "q"})).unwrap();
        call(
            s,
            "feature.add",
            json!({"part": "q", "type": "box", "id": "b", "params": {"x": 40, "y": 20, "z": 5}}),
        )
        .unwrap();
        for (id, x) in [("h1", 10), ("h2", 30)] {
            call(
                s,
                "feature.add",
                json!({"part": "q", "type": "cylinder", "id": id,
                       "params": {"radius": 1, "height": 5},
                       "placement": {"origin": [x, 10, 0]}, "operation": "cut"}),
            )
            .unwrap();
        }
        let body = call(s, "inspect", json!({"part": "q"})).unwrap()["bodies"][0].clone();
        let rim = |feature: &str| -> String {
            body["edges"]
                .as_array()
                .unwrap()
                .iter()
                .find(|e| {
                    e["origin"]["feature"] == feature
                        && e["curve"]["type"] == "circle"
                        && e["curve"]["frame"]["origin"][2].as_f64() == Some(0.005)
                })
                .map(|e| format!("q/b/{}", e["name"].as_str().unwrap()))
                .unwrap_or_else(|| panic!("{body}"))
        };
        (rim("h1"), rim("h2"))
    }

    #[test]
    fn projected_along_axes_references_and_the_screen() {
        let (_dir, mut s, body) = boxed();
        let (a, b) = big_pair(&mut s, &body);
        // The box is 1 × 2 × 3 mm: its 2 × 3 faces are 1 mm apart along x.
        let axis = "x";
        let r = call(
            &mut s,
            "measure",
            json!({"picks": [a, b], "mode": "projected", "onto": axis}),
        )
        .unwrap();
        assert_eq!(r["distance"]["value"], "1 mm", "{r}");
        assert_eq!(r["distance"]["exact"], true);
        // Across, they overlap: 0.
        let across = if axis == "x" { "y" } else { "x" };
        let r = call(
            &mut s,
            "measure",
            json!({"picks": [a, b], "mode": "projected", "onto": across}),
        )
        .unwrap();
        assert_eq!(r["distance"]["value"], "0 mm");
        // Two points, in the plane square to z.
        let r = call(
            &mut s,
            "measure",
            json!({"picks": [{"point": [0, 0, 0]}, {"point": ["3 mm", "4 mm", "12 mm"]}],
            "mode": "projected", "onto": "z", "in_plane": true}),
        )
        .unwrap();
        assert_eq!(r["distance"]["value"], "5 mm");
        // A direction given; and the screen with no camera is refused.
        let r = call(
            &mut s,
            "measure",
            json!({"picks": [{"point": [0, 0, 0]}, {"point": ["3 mm", "4 mm", 0]}],
            "mode": "projected", "onto": {"direction": [0, 2, 0]}}),
        )
        .unwrap();
        assert_eq!(r["distance"]["value"], "4 mm");
        let e = call(
            &mut s,
            "measure",
            json!({"picks": [a, b], "mode": "projected", "onto": "screen"}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
        let e = call(
            &mut s,
            "measure",
            json!({"picks": [a, b], "mode": "projected"}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
    }

    #[test]
    fn along_an_edge_between_two_points_on_it() {
        let (_dir, mut s, body) = boxed();
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "cylinder", "id": "c",
            "params": {"radius": 3, "height": 8}, "placement": {"origin": [10, 0, 0]}}),
        )
        .unwrap();
        let v = call(&mut s, "inspect", json!({"part": "p", "feature": "c"})).unwrap();
        // Its top circle.
        let rim = v["bodies"][0]["edges"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| {
                e["curve"]["type"] == "circle"
                    && e["curve"]["frame"]["origin"][2].as_f64() == Some(0.008)
            })
            .map(|e| format!("p/c/{}", e["name"].as_str().unwrap()))
            .unwrap();
        let r = call(
            &mut s,
            "measure",
            json!({"mode": "along", "picks": [
            {"ref": rim, "at": "quadrant", "n": 0}, {"ref": rim, "at": "quadrant", "n": 1}]}),
        )
        .unwrap();
        let quarter = core::f64::consts::PI * 0.003 / 2.0;
        assert!(
            (r["length"]["m"].as_f64().unwrap() - quarter).abs() < 1e-12,
            "{r}"
        );
        // Points on two edges are refused.
        let edge = format!("p/b/{}", body["edges"][0]["name"].as_str().unwrap());
        let e = call(
            &mut s,
            "measure",
            json!({"mode": "along", "picks": [
            {"ref": rim, "at": "start"}, {"ref": edge, "at": "start"}]}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
    }

    #[test]
    fn clearance_says_how_far_or_that_they_interfere() {
        // Plates 100 × 50 × 5 mm: a2 100 mm past a1's end, a3 overlapping
        // it by 1 mm.
        let (dir, mut s) = project();
        for (id, x) in [("a1", 0.0), ("a2", 0.2), ("a3", 0.099)] {
            place_in(
                dir.path(),
                "frame",
                id,
                "plate",
                json!("working"),
                [x, 0.0, 0.0],
            );
        }
        s.refresh().unwrap();
        let r = call(
            &mut s,
            "measure",
            json!({"mode": "clearance", "picks": ["frame/a1", "frame/a2"]}),
        )
        .unwrap();
        assert!(
            (r["distance"]["m"].as_f64().unwrap() - 0.1).abs() < 1e-9,
            "{r}"
        );
        assert_eq!(r["interferes"], false);
        let r = call(
            &mut s,
            "measure",
            json!({"mode": "clearance", "picks": ["frame/a1", "frame/a3"]}),
        )
        .unwrap();
        assert_eq!(
            (&r["distance"]["value"], &r["interferes"]),
            (&json!("0 mm"), &json!(true)),
            "{r}"
        );
        // Faces aren't solids.
        let body = call(&mut s, "inspect", json!({"part": "plate"})).unwrap()["bodies"][0].clone();
        let f = format!("plate/slab/{}", body["faces"][0]["name"].as_str().unwrap());
        assert_eq!(
            call(
                &mut s,
                "measure",
                json!({"mode": "clearance", "picks": [f, "frame/a2"]})
            )
            .unwrap_err()
            .code,
            Code::InvalidParam
        );
    }

    #[test]
    fn components_and_coordinates_in_a_coordinate_system() {
        let (_dir, mut s, body) = boxed();
        // At (2, 0, 1) mm, turned a quarter about z: its x is the world's y.
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "coordinate_system", "id": "cs", "by": "offset",
                   "from": "world", "translate": ["2 mm", "0 mm", "1 mm"],
                   "rotate": [{"about": "z", "angle": "90 deg"}]}),
        )
        .unwrap();
        let pts = json!([{"point": [0, 0, 0]}, {"point": ["3 mm", "4 mm", "12 mm"]}]);
        let r = call(&mut s, "measure", json!({"picks": pts, "frame": "p/cs"})).unwrap();
        let c = |k: &str| r["components"][k]["m"].as_f64().unwrap();
        assert!((c("dx") - 0.004).abs() < 1e-15, "{r}");
        assert!((c("dy") + 0.003).abs() < 1e-15, "{r}");
        assert!((c("dz") - 0.012).abs() < 1e-15, "{r}");
        assert!(
            r.get("coordinates").is_none(),
            "two points: components only"
        );
        // One point: its coordinates in the system.
        let r = call(
            &mut s,
            "measure",
            json!({"picks": [{"point": ["3 mm", "4 mm", "12 mm"]}], "frame": "p/cs"}),
        )
        .unwrap();
        let k = |a: &str| r["coordinates"][a]["m"].as_f64().unwrap();
        assert!((k("x") - 0.004).abs() < 1e-15, "{r}");
        assert!((k("y") + 0.001).abs() < 1e-15, "{r}");
        assert!((k("z") - 0.011).abs() < 1e-15, "{r}");
        // A vertex, and a datum point, alike.
        let v = format!("p/b/{}", body["vertices"][0]["name"].as_str().unwrap());
        let r = call(&mut s, "measure", json!({"picks": [v], "frame": "p/cs"})).unwrap();
        assert!(r["coordinates"]["x"]["m"].is_number(), "{r}");
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "point", "id": "q", "by": "coordinates",
                   "coordinates": ["2 mm", "5 mm", "1 mm"]}),
        )
        .unwrap();
        let r = call(
            &mut s,
            "measure",
            json!({"picks": ["p/q"], "frame": "p/cs"}),
        )
        .unwrap();
        assert!(
            (r["coordinates"]["x"]["m"].as_f64().unwrap() - 0.005).abs() < 1e-15,
            "{r}"
        );
        // A datum plane gives components but no coordinates, as before.
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "plane", "id": "d", "by": "offset", "from": "xy",
                   "distance": 1}),
        )
        .unwrap();
        let r = call(&mut s, "measure", json!({"picks": ["p/q"], "frame": "p/d"})).unwrap();
        assert!(r.get("coordinates").is_none(), "{r}");
    }

    #[test]
    fn a_sketch_point_is_measured_as_a_point() {
        let (_dir, mut s, _) = boxed();
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "sketch", "id": "sk", "plane": "xy"}),
        )
        .unwrap();
        call(
            &mut s,
            "sketch.edit",
            json!({"part": "p", "sketch": "sk", "ops": [
                {"op": "add", "id": "p1", "type": "point", "at": [3, 4]},
                {"op": "add", "type": "fix", "a": "p1"},
                {"op": "add", "id": "p2", "type": "point", "at": [8, 4]},
                {"op": "add", "type": "fix", "a": "p2"},
                {"op": "add", "id": "l1", "type": "line", "start": "p1", "end": "p2"}]}),
        )
        .unwrap();
        // Alone: where it is, as a datum point answers.
        let r = call(&mut s, "measure", json!({"picks": ["p/sk/p1"]})).unwrap();
        assert_eq!(r["kind"], "sketch point", "{r}");
        assert_eq!(r["origin"]["m"], json!([0.003, 0.004, 0.0]), "{r}");
        // Two of them: the distance between, in closed form.
        let r = call(&mut s, "measure", json!({"picks": ["p/sk/p1", "p/sk/p2"]})).unwrap();
        assert_eq!(r["distance"]["m"], 0.005, "{r}");
        // In a coordinate system: its coordinates. The system is at
        // (2, 0, 1) mm, turned a quarter about z, so its x is the world's y.
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "coordinate_system", "id": "cs", "by": "offset",
                   "from": "world", "translate": ["2 mm", "0 mm", "1 mm"],
                   "rotate": [{"about": "z", "angle": "90 deg"}]}),
        )
        .unwrap();
        let r = call(
            &mut s,
            "measure",
            json!({"picks": ["p/sk/p1"], "frame": "p/cs"}),
        )
        .unwrap();
        let k = |a: &str| r["coordinates"][a]["m"].as_f64().unwrap();
        assert!((k("x") - 0.004).abs() < 1e-15, "{r}");
        assert!((k("y") + 0.001).abs() < 1e-15, "{r}");
        assert!((k("z") + 0.001).abs() < 1e-15, "{r}");
        // A sketch's line is still refused.
        let e = call(&mut s, "measure", json!({"picks": ["p/sk/l1"]})).unwrap_err();
        assert_eq!(e.code, Code::InvalidParam, "{e}");
        assert!(e.message.contains("sketch entity"), "{e}");
    }

    #[test]
    fn components_in_the_world_and_in_a_turned_frame() {
        let (_dir, mut s, _) = boxed();
        let pts = json!([{"point": [0, 0, 0]}, {"point": ["3 mm", "4 mm", "12 mm"]}]);
        let r = call(&mut s, "measure", json!({"picks": pts})).unwrap();
        let c = &r["components"];
        assert_eq!(
            (&c["dx"]["value"], &c["dy"]["value"], &c["dz"]["value"]),
            (&json!("3 mm"), &json!("4 mm"), &json!("12 mm")),
            "{r}"
        );
        // A datum plane through z, turned 30° from zx: the components turn
        // with its frame and keep their length.
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "plane", "id": "d1", "by": "angle", "from": "zx",
                   "about": "z", "angle": "30 deg"}),
        )
        .unwrap();
        let r = call(&mut s, "measure", json!({"picks": pts, "frame": "p/d1"})).unwrap();
        let c: Vec<f64> = ["dx", "dy", "dz"]
            .iter()
            .map(|k| r["components"][*k]["m"].as_f64().unwrap())
            .collect();
        let sq: f64 = c.iter().map(|x| x * x).sum();
        assert!((sq - 169e-6).abs() < 1e-15, "{r}");
        assert!(
            c.iter()
                .zip([0.003, 0.004, 0.012])
                .any(|(x, w)| (x - w).abs() > 1e-6),
            "turned: {r}"
        );
        let e = call(&mut s, "measure", json!({"picks": pts, "frame": "p/b"})).unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
    }

    #[test]
    fn a_spec_runs_again_to_the_same_bytes_and_precision_is_only_text() {
        let (_dir, mut s, body) = boxed();
        let (a, b) = big_pair(&mut s, &body);
        let args = json!({"picks": [a, {"ref": b, "at": "point", "point": ["0.5 mm", "1 mm", "1 mm"]}],
                          "mode": "max", "unit": "in", "precision": 4});
        let r = call(&mut s, "measure", args.clone()).unwrap();
        let spec = r["spec"].clone();
        assert_eq!(
            spec,
            json!({"picks": args["picks"], "mode": "max", "unit": "in", "precision": 4})
        );
        let again = call(&mut s, "measure", spec.clone()).unwrap();
        assert_eq!(
            crate::doc::canonical::to_string(&again),
            crate::doc::canonical::to_string(&r)
        );
        // Precision: four decimals in inches; metres untouched.
        assert!(
            r["distance"]["value"].as_str().unwrap().ends_with(" in"),
            "{r}"
        );
        let text = r["distance"]["value"].as_str().unwrap();
        assert_eq!(
            text.split('.')
                .nth(1)
                .map(|d| d.trim_end_matches(" in").len()),
            Some(4),
            "{text}"
        );
        let plain = call(
            &mut s,
            "measure",
            json!({"picks": args["picks"], "mode": "max"}),
        )
        .unwrap();
        assert_eq!(plain["distance"]["m"], r["distance"]["m"]);
    }

    /// Review of #1309: `unit` changes only the text, never where free
    /// points are; precision is bounded.
    #[test]
    fn unit_is_only_text_and_precision_is_bounded() {
        let (_dir, mut s, _) = boxed();
        let pts = json!([{"point": [0, 0, 0]}, {"point": [3, 4, 12]}]);
        let mm = call(&mut s, "measure", json!({"picks": pts})).unwrap();
        let inch = call(&mut s, "measure", json!({"picks": pts, "unit": "in"})).unwrap();
        assert_eq!(mm["distance"]["m"], inch["distance"]["m"], "{inch}");
        assert!(inch["distance"]["value"].as_str().unwrap().ends_with(" in"));
        let e = call(
            &mut s,
            "measure",
            json!({"picks": pts, "precision": 4000000000u32}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
        assert!(call(&mut s, "measure", json!({"picks": pts, "precision": 17})).is_ok());
    }

    #[test]
    fn a_spec_is_written_as_the_cli_line_that_makes_it() {
        let spec = json!({"picks": ["p/b/1", {"ref": "p/b/2", "at": "quadrant", "n": 1},
                                    {"intersection": ["p/b/3", "p/b/4"]}, {"point": ["1 mm", 0, 0]}],
                          "mode": "projected", "onto": {"direction": [0.0, 0.0, -1.0], "from": "screen"},
                          "in_plane": true, "unit": "in", "precision": 3});
        assert_eq!(
            super::command(&spec),
            "ryucad measure p/b/1 p/b/2@q1 p/b/3^p/b/4 @1 mm,0,0 --mode projected --onto screen --unit in --precision 3 --in-plane"
        );
    }

    fn measure(s: &mut crate::session::Session, refs: &[String]) -> Value {
        call(s, "measure", json!({"entities": refs})).unwrap()
    }

    #[test]
    fn a_boxs_entities_and_the_distance_between_its_faces() {
        let (_dir, mut s, body) = boxed();
        let faces: Vec<String> = body["faces"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| format!("p/b/{}", f["name"].as_str().unwrap()))
            .collect();
        let mut areas: Vec<f64> = faces
            .iter()
            .map(|f| {
                let v = measure(&mut s, std::slice::from_ref(f));
                assert_eq!(
                    (&v["kind"], &v["shape"]["type"]),
                    (&json!("face"), &json!("plane"))
                );
                assert!(v["area"]["bound_m2"].as_f64().unwrap() < 1e-15, "{v}");
                (v["area"]["m2"].as_f64().unwrap() * 1e6 * 1e6).round() / 1e6
            })
            .collect();
        areas.sort_by(f64::total_cmp);
        assert_eq!(areas, [2.0, 2.0, 3.0, 3.0, 6.0, 6.0]);
        // The two 2 × 3 faces face each other a millimetre apart.
        let big: Vec<&String> = faces
            .iter()
            .filter(|f| {
                let v = measure(&mut s, std::slice::from_ref(f));
                (v["area"]["m2"].as_f64().unwrap() - 6e-6).abs() < 1e-12
            })
            .collect();
        let v = measure(&mut s, &[big[0].clone(), big[1].clone()]);
        assert_eq!(v["distance"]["m"], json!(0.001), "{v}");
        assert_eq!(v["distance"]["exact"], true);
        assert_eq!(v["distance"]["value"], "1 mm");
        assert_eq!(v["angle"]["value"], "180 deg");
        let edge = format!("p/b/{}", body["edges"][0]["name"].as_str().unwrap());
        let v = measure(&mut s, &[edge]);
        assert_eq!(
            (&v["kind"], &v["shape"]["type"]),
            (&json!("edge"), &json!("line"))
        );
        assert_eq!(v["length"]["exact"], true);
        let vertex = format!("p/b/{}", body["vertices"][0]["name"].as_str().unwrap());
        let v = measure(&mut s, &[vertex]);
        assert!(v["point"]["m"].is_array(), "{v}");
        let v = measure(&mut s, &["p/b".to_owned()]);
        assert_eq!(v["kind"], "solid");
        assert!(
            (v["volume"]["m3"].as_f64().unwrap() - 6e-9).abs() < 1e-20,
            "{v}"
        );
        assert_eq!(v["volume"]["value"], "6 mm^3");
    }

    #[test]
    fn occurrences_are_measured_where_their_assembly_puts_them() {
        let (dir, mut s) = project();
        place_in(
            dir.path(),
            "frame",
            "p1",
            "plate",
            json!("working"),
            [0.0, 0.0, 0.0],
        );
        place_in(
            dir.path(),
            "frame",
            "b1",
            "bolt",
            json!("working"),
            [0.2, 0.0, 0.0],
        );
        s.refresh().unwrap();
        let v = measure(&mut s, &["frame/p1".to_owned(), "frame/b1".to_owned()]);
        // The bolt's axis is 100 mm past the plate's end, its radius 3 mm.
        let d = v["distance"]["m"].as_f64().unwrap();
        assert!((d - 0.097).abs() < 1e-9, "{v}");
        assert!(
            v["distance"]["bound_m"].as_f64().unwrap() < 1e-4 * 0.25,
            "{v}"
        );
        assert_eq!(v["kinds"], json!(["occurrence", "occurrence"]));
        assert!(v.get("angle").is_none());
    }

    /// #1053: two holes 20 mm apart in a plate: their bores say the
    /// distance between their axes, and their rims between their centres,
    /// beside the nearest distance; an entity with no centre says none.
    #[test]
    fn two_holes_say_how_far_apart_their_centres_are() {
        let (_dir, mut s) = fresh();
        call(&mut s, "part.create", json!({"part": "p"})).unwrap();
        call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "box", "id": "b", "params": {"x": 40, "y": 20, "z": 5}}),
        )
        .unwrap();
        for (id, x) in [("h1", 10), ("h2", 30)] {
            call(
                &mut s,
                "feature.add",
                json!({"part": "p", "type": "cylinder", "id": id,
                       "params": {"radius": 2, "height": 5},
                       "placement": {"origin": [x, 10, 0]}, "operation": "cut"}),
            )
            .unwrap();
        }
        let body = call(&mut s, "inspect", json!({"part": "p"})).unwrap()["bodies"][0].clone();
        let named = |feature: &str, list: &str, key: &str, kind: &str| -> Vec<String> {
            body[list]
                .as_array()
                .unwrap()
                .iter()
                .filter(|e| e["origin"]["feature"] == feature && e[key]["type"] == kind)
                .map(|e| format!("p/b/{}", e["name"].as_str().unwrap()))
                .collect()
        };
        // The bores: a cylindrical face each, their axes 20 mm apart.
        let (f1, f2) = (
            named("h1", "faces", "surface", "cylinder"),
            named("h2", "faces", "surface", "cylinder"),
        );
        assert_eq!((f1.len(), f2.len()), (1, 1), "{body}");
        let v = measure(&mut s, &[f1[0].clone(), f2[0].clone()]);
        assert_eq!(v["centres"]["distance"]["value"], "20 mm", "{v}");
        assert_eq!(v["centres"]["axis_distance"]["value"], "20 mm", "{v}");
        assert_eq!(v["centres"]["parallel"], true, "{v}");
        assert_eq!(v["distance"]["value"], "16 mm", "{v}");
        // A rim of each: circular edges, their centres 20 mm apart.
        let (e1, e2) = (
            named("h1", "edges", "curve", "circle"),
            named("h2", "edges", "curve", "circle"),
        );
        assert!(!e1.is_empty() && !e2.is_empty(), "{body}");
        let v = measure(&mut s, &[e1[0].clone(), e2[0].clone()]);
        assert_eq!(v["centres"]["distance"]["value"], "20 mm", "{v}");
        assert!(v["centres"].get("parallel").is_none(), "{v}");
        // A bore and its own rim: the rim's centre is on the bore's axis.
        let v = measure(&mut s, &[f1[0].clone(), e1[0].clone()]);
        assert_eq!(v["centres"]["distance"]["value"], "0 mm", "{v}");
        // A bore and a box edge: no centres.
        let plain = named("b", "edges", "curve", "line");
        let v = measure(&mut s, &[f1[0].clone(), plain[0].clone()]);
        assert!(v.get("centres").is_none(), "{v}");
    }

    #[test]
    fn numbers_are_written_to_ten_digits() {
        assert_eq!(number(0.1 + 0.2), "0.3");
        assert_eq!(number(-0.0), "0");
        assert_eq!(number(12.5), "12.5");
        assert_eq!(number(5.551115123125783e-16), "5.551115123e-16");
        assert_eq!(number(2.0e20), "2e20");
    }

    #[test]
    fn refusals() {
        let (_dir, mut s, body) = boxed();
        let e = call(&mut s, "measure", json!({"entities": []})).unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
        let e = call(&mut s, "measure", json!({"entities": ["p/c"]})).unwrap_err();
        assert_eq!(e.code, Code::NotFound);
        let vertex = format!("p/b/{}", body["vertices"][0]["name"].as_str().unwrap());
        let face = format!("p/b/{}", body["faces"][0]["name"].as_str().unwrap());
        // A vertex and a face: a distance, but no angle.
        let v = call(&mut s, "measure", json!({"entities": [vertex, face]})).unwrap();
        assert!(
            v.get("angle").is_none() && v["distance"]["exact"] == true,
            "{v}"
        );
        let e = call(
            &mut s,
            "measure",
            json!({"entities": ["p/b"], "rev": "HEAD"}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::NotAGitRepo);
    }
}
