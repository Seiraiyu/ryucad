//! Connectors: frames on the parts an assembly's instances place, defined
//! from named faces, edges and vertices (design 72), for mates and
//! instance patterns.
//!
//! A connector's frame, in the coordinates of the part it is on:
//!
//! | Entity | Origin | z | x |
//! |---|---|---|---|
//! | vertex | its point | the part's z | the part's x |
//! | straight edge | the part origin projected onto its line | along its curve | the part's x made perpendicular, else y |
//! | circular edge | the circle's centre | the circle's axis | the circle's x |
//! | planar face | the part origin projected onto it | outward normal | the part's x made perpendicular, else y |
//! | cylindrical or conical face | the part origin projected onto the axis | the surface's axis, either way for a revolute or cylindrical mate (below) | the surface's x |
//! | spherical face | the centre | the part's z | the part's x |
//! | `origin` | the part origin | z | x |
//!
//! Anything else (a NURBS or swept face, a torus, an ellipse or a spline
//! edge) is `connector_unsupported`. The offset then moves the frame in
//! its own axes, turns it about its own axes in order, and turns it over
//! about its x.
//!
//! A revolute or cylindrical mate with neither connector flipped turns a
//! cylindrical or conical face's frame over about its x where its z
//! points against the other connector's at the poses the instances hold:
//! such an axis has no way of its own (a hole's points down its drill, a
//! cut's along its placement), and the mate would turn the part over to
//! agree (#770).
//! Connectors on parts deeper in subassemblies are carried through the
//! poses that place them, and a path ending at a subassembly is at its own
//! frame (ryucad 43.A).

use crate::assembly::{Occurrence, Placed, path_text};
use crate::doc::assembly::Pose as DocPose;
use crate::doc::id::{CopyKey, Id};
use crate::doc::mate::{At, Connector, Offset};
use crate::error::{Code, Error, Result};
use ryukei::geom::{Curve, Rigid, Surface};
use ryukei::topo::{Body, EntityId, Sense};
use ryumate::Pose;

/// A rigid placement as the solver takes it.
pub fn pose(r: &Rigid) -> Pose {
    let t = r.translation_part();
    Pose {
        rotation: r.rotation_matrix(),
        origin: [t.x, t.y, t.z],
    }
}

/// How far a solved origin may be from a whole nanometre and still be
/// written as it (#1448, #1461): a picometre, a hundredth of the mate
/// solver's tolerance (`SOLVE_TOL`, 1e-10), so a pose snapped still holds
/// its mates and a solve from it takes no step.
const SOLVED_REACH_M: f64 = 1e-12;

/// A solved origin component as a file holds it: the whole nanometre within
/// [`SOLVED_REACH_M`], else as it is. `*` and `/` are correctly rounded
/// in IEEE arithmetic and `round` is exact, with no fused multiply-add, so
/// the bits are the same on every platform.
pub(crate) fn snap_solved(x: f64) -> f64 {
    let at = (x * 1e9).round() / 1e9;
    if (at - x).abs() <= SOLVED_REACH_M {
        if at == 0.0 { 0.0 } else { at }
    } else {
        x
    }
}

/// A solved pose as a file holds it: its origin, each component at the
/// nanometre it rounds to ([`snap_solved`]), and its z and x axes, `-0`
/// written as `0` and the axes snapped ([`DocPose::snapped`]).
pub fn doc_pose(p: &Pose) -> DocPose {
    let mut d = DocPose {
        origin_m: p.origin,
        z: p.axis(2),
        x: p.axis(0),
    }
    .snapped();
    d.origin_m = d.origin_m.map(snap_solved);
    d
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(a: [f64; 3]) -> Option<[f64; 3]> {
    let n = ryukei::math::sqrt(dot(a, a));
    (n > 1e-9).then(|| a.map(|c| c / n))
}

/// `v` with its part along unit `z` taken away, made unit; `None` when
/// nothing is left.
fn perpendicular(v: [f64; 3], z: [f64; 3]) -> Option<[f64; 3]> {
    let d = dot(v, z);
    unit([v[0] - d * z[0], v[1] - d * z[1], v[2] - d * z[2]])
}

/// The frame with origin `o`, axis `z` (unit) and x the part's x made
/// perpendicular to it, else its y.
fn with_part_x(o: [f64; 3], z: [f64; 3]) -> Pose {
    let x = perpendicular([1.0, 0.0, 0.0], z)
        .or_else(|| perpendicular([0.0, 1.0, 0.0], z))
        .expect("x or y is off any axis");
    Pose::from_axes(o, x, cross(z, x), z)
}

/// The foot of the part origin on the line through `o` along unit `d`.
fn foot(o: [f64; 3], d: [f64; 3]) -> [f64; 3] {
    let t = -dot(o, d);
    [o[0] + t * d[0], o[1] + t * d[1], o[2] + t * d[2]]
}

pub(crate) fn frame_of(f: &ryukei::geom::Frame) -> Pose {
    let v = |u: ryukei::geom::UnitVector3| {
        let g = u.get();
        [g.x, g.y, g.z]
    };
    let o = f.origin();
    Pose::from_axes([o.x, o.y, o.z], v(f.x()), v(f.y()), v(f.z()))
}

/// The frame entity `e` of `body` defines, in its part's coordinates, or
/// what it is when it defines none.
pub fn entity_frame(body: &Body, e: EntityId) -> core::result::Result<Pose, &'static str> {
    let xyz = |p: ryukei::geom::Point3| [p.x, p.y, p.z];
    match e {
        EntityId::Vertex(v) => {
            let p = body.vertex(v).expect("a live vertex").point;
            Ok(Pose {
                origin: xyz(p),
                ..Pose::IDENTITY
            })
        }
        EntityId::Edge(id) => {
            let edge = body.edge(id).expect("a live edge");
            match body.curve(edge.curve) {
                Some(Curve::Line(l)) => {
                    let d = l.dir().get();
                    let d = [d.x, d.y, d.z];
                    Ok(with_part_x(foot(xyz(l.origin()), d), d))
                }
                Some(Curve::Circle(c)) => Ok(frame_of(c.frame())),
                Some(Curve::Ellipse(_)) => Err("an elliptical edge"),
                _ => Err("a spline edge"),
            }
        }
        EntityId::Face(f) => {
            let face = body.face(f).expect("a live face");
            let s = body.surface(face.surface).expect("a face's surface");
            match s {
                Surface::Plane(p) => {
                    let fr = frame_of(p.frame());
                    let z = fr.axis(2);
                    let z = if face.sense == Sense::Reversed {
                        z.map(|c| -c)
                    } else {
                        z
                    };
                    // The part origin projected onto the plane.
                    let d = dot(fr.origin, z);
                    Ok(with_part_x([d * z[0], d * z[1], d * z[2]], z))
                }
                Surface::Cylinder(_) | Surface::Cone(_) => {
                    let mut fr = frame_of(s.frame().expect("an analytic surface"));
                    fr.origin = foot(fr.origin, fr.axis(2));
                    Ok(fr)
                }
                Surface::Sphere(_) => Ok(Pose {
                    origin: frame_of(s.frame().expect("an analytic surface")).origin,
                    ..Pose::IDENTITY
                }),
                Surface::Torus(_) => Err("a toroidal face"),
                _ => Err("a spline or swept face"),
            }
        }
        _ => Err("not a face, edge or vertex"),
    }
}

/// Turn `t` as a pose. A whole number of quarter turns about x or y is
/// exact (each axis a signed unit axis), so a part stood on its side has
/// exact axes. A turn about z, or any other angle, goes through the
/// rotation, as `rotate` always has, so no frame written before ryucad
/// 43.A moves.
fn turn(t: &crate::doc::mate::Turn) -> Pose {
    use crate::doc::pattern::OriginAxis;
    let radians = t.angle.radians();
    let quarters = radians / core::f64::consts::FRAC_PI_2;
    let whole = quarters.round();
    if t.about != OriginAxis::Z && (quarters - whole).abs() < 1e-12 {
        let (c, s) = match whole.rem_euclid(4.0) as u8 {
            0 => (1.0, 0.0),
            1 => (0.0, 1.0),
            2 => (-1.0, 0.0),
            _ => (0.0, -1.0),
        };
        return match t.about {
            OriginAxis::X => Pose::from_axes([0.0; 3], [1.0, 0.0, 0.0], [0.0, c, s], [0.0, -s, c]),
            _ => Pose::from_axes([0.0; 3], [c, 0.0, -s], [0.0, 1.0, 0.0], [s, 0.0, c]),
        };
    }
    let axis = match t.about {
        OriginAxis::X => ryukei::geom::UnitVector3::X,
        OriginAxis::Y => ryukei::geom::UnitVector3::Y,
        OriginAxis::Z => ryukei::geom::UnitVector3::Z,
    };
    pose(&Rigid::rotation(axis, radians))
}

/// `frame` moved by `offset` in its own axes: along them by its origin,
/// then turned by each turn in order about its own axes as turned so far,
/// then turned over about its x.
pub fn offset(frame: &Pose, offset: &Offset) -> Pose {
    let mut out = *frame;
    if let Some(o) = &offset.origin {
        let d = o.each_ref().map(|q| q.meters());
        let moved = frame.turn(d);
        for (x, m) in out.origin.iter_mut().zip(moved) {
            *x += m;
        }
    }
    for t in &offset.turns {
        let at = out.origin;
        out = out.then_after(&turn(t));
        out.origin = at;
    }
    if offset.flip {
        let at = out.origin;
        // Half a turn about x, exactly: y and z change sign.
        let flip = Pose::from_axes(
            [0.0; 3],
            [1.0, 0.0, 0.0],
            [0.0, -1.0, 0.0],
            [0.0, 0.0, -1.0],
        );
        out = out.then_after(&flip);
        out.origin = at;
    }
    out
}

/// `frame` turned so its axis `axis` is its z, exactly (a mate's axis,
/// ryucad 43.A): for x a quarter turn about its y (x onto -z), for y a
/// quarter turn back about its x (y onto -z); z as it is.
pub fn onto_axis(frame: &Pose, axis: crate::doc::pattern::OriginAxis) -> Pose {
    use crate::doc::pattern::OriginAxis;
    let neg = |v: [f64; 3]| v.map(|c| -c);
    let (x, y, z) = (frame.axis(0), frame.axis(1), frame.axis(2));
    match axis {
        OriginAxis::Z => *frame,
        OriginAxis::X => Pose::from_axes(frame.origin, neg(z), y, x),
        OriginAxis::Y => Pose::from_axes(frame.origin, x, neg(z), y),
    }
}

/// What a connector is on, once resolved: an instance of the assembly, or
/// a copy of a pattern's seed; and the frame in that instance's part
/// coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub instance: Id,
    pub copy: Option<(Id, CopyKey)>,
    pub frame: Pose,
    /// Where its entity went, when a later feature of its part split or
    /// merged it and the connector followed (design 447).
    pub followed: Option<crate::reference::Trail>,
    /// Whether its frame is a cylindrical or conical face's: its axis has
    /// no way of its own (#770).
    pub axial: bool,
}

/// What a connector is resolved in: an assembly's instances, by ID, and
/// the copies its instance patterns place.
pub trait Scope {
    /// Instance `id`'s result, if the assembly lists one.
    fn instance(&self, id: &Id) -> Option<core::result::Result<&Placed, &Error>>;

    /// Whether pattern `pattern` places a copy of `seed` keyed `key`, or
    /// why it failed; `None` when the assembly has no such pattern.
    fn places(&self, pattern: &Id, seed: &Id, key: &CopyKey) -> Option<Result<bool>>;
}

/// Resolves connector `c`, held by `owner` in its `role`, in `scope`: at
/// an entity or datum of a part its path ends at, that part's origin, or
/// the own frame of an assembly its path ends at (a subassembly, or the
/// instance itself when it places one).
pub fn resolve(owner: &Id, role: &str, c: &Connector, scope: &dyn Scope) -> Result<Found> {
    let text = c.text();
    let fail = |code, msg: String| {
        Error::new(code, format!("{owner}: its {role} {text} {msg}"))
            .with("feature", owner)
            .with("role", role)
            .with("connector", &text)
    };
    let (instance, inside, copy) = match &c.copy {
        None => (c.root.clone(), &c.rest[..], None),
        Some(key) => {
            let seed = c.rest[0].clone();
            match scope.places(&c.root, &seed, key) {
                None => {
                    return Err(fail(
                        Code::NotFound,
                        format!("names pattern {}, which the assembly doesn't have", c.root),
                    ));
                }
                Some(Err(e)) => {
                    return Err(fail(
                        Code::DependencyFailed,
                        format!("names a copy of pattern {}, which failed", c.root),
                    )
                    .with("dependency", &c.root)
                    .with("cause", e.code));
                }
                Some(Ok(false)) => {
                    return Err(fail(
                        Code::NotFound,
                        format!(
                            "names a copy pattern {} doesn't place (of {seed}, at {})",
                            c.root,
                            key.text()
                        ),
                    ));
                }
                Some(Ok(true)) => {}
            }
            (seed, &c.rest[1..], Some((c.root.clone(), key.clone())))
        }
    };
    let p = match scope.instance(&instance) {
        None => {
            return Err(fail(
                Code::NotFound,
                format!("names {instance}, which isn't an instance the assembly lists"),
            ));
        }
        Some(Err(e)) => {
            return Err(fail(
                Code::DependencyFailed,
                format!("names {instance}, which failed to rebuild"),
            )
            .with("dependency", &instance)
            .with("cause", e.code));
        }
        Some(Ok(p)) => p,
    };
    let o = p.model.occurrences.iter().find(|o| o.path == inside);
    // A path ending at an assembly (the instance's own, or a subassembly
    // under it) is at that assembly's own frame (ryucad 43.A).
    let assembly_frame = match o {
        Some(_) => None,
        None if inside.is_empty() && p.model.assembly => Some(Rigid::IDENTITY),
        None => p
            .model
            .frames
            .iter()
            .find(|(f, _)| f == inside)
            .map(|(_, r)| *r),
    };
    let named = || {
        if inside.is_empty() {
            instance.to_string()
        } else {
            format!("{instance}/{}", path_text(inside))
        }
    };
    if let Some(r) = assembly_frame {
        if c.at != At::Origin {
            return Err(fail(
                Code::NotFound,
                format!(
                    "names {}, an assembly: give a part under it for an entity or a datum, or no entity for its frame",
                    named()
                ),
            )
            .with("kind", "assembly"));
        }
        return Ok(Found {
            instance,
            copy,
            frame: offset(&pose(&r), &c.offset),
            followed: None,
            axial: false,
        });
    }
    let Some(o) = o else {
        return Err(fail(
            Code::NotFound,
            format!("names {}, where {} places no part", named(), p.part),
        ));
    };
    let (on_part, followed, axial) = match &c.at {
        At::Origin => (Pose::IDENTITY, None, false),
        At::Datum(d) => (
            datum(o, d).map_err(|(code, msg)| {
                fail(code, msg)
                    .with("part", &o.part)
                    .with("rev", o.rev.to_json())
            })?,
            None,
            false,
        ),
        At::Entity(r) => entity(o, r).map_err(|miss| {
            let mut e = fail(miss.code, miss.message)
                .with("part", &o.part)
                .with("rev", o.rev.to_json());
            if matches!(miss.code, Code::ReferenceUnresolved | Code::ReferenceSplit) {
                e = e.with("solid", &r.feature);
            }
            // The pieces, written as the assembly names them, are the
            // session's to add (`Session::explain`).
            if let Some((reason, t)) = miss.split {
                e = e.with("reason", reason);
                if let Some(by) = &t.by {
                    e = e.with("removed_by", by);
                }
            }
            e
        })?,
    };
    let frame = pose(&o.pose).then_after(&on_part);
    Ok(Found {
        instance,
        copy,
        frame: offset(&frame, &c.offset),
        followed,
        axial,
    })
}

/// The frame datum `d` of occurrence `o`'s part gives, in its part's
/// coordinates: a plane's own frame, an axis with z along it and x by the
/// part's rule, a point with the part's axes.
fn datum(o: &Occurrence, d: &Id) -> core::result::Result<Pose, (Code, String)> {
    let Some((_, m)) = o.datums.iter().find(|(id, _)| id == d) else {
        return Err((
            Code::NotFound,
            format!(
                "names {d}, which is no datum of {} that built at {}",
                o.part,
                o.rev.text()
            ),
        ));
    };
    let v = |u: ryukei::geom::Vector3| [u.x, u.y, u.z];
    Ok(match &m.geom {
        crate::geometry::Geom::Plane(p) => frame_of(&p.frame),
        crate::geometry::Geom::Axis(a) => {
            let d = v(a.dir.get());
            with_part_x(foot(v(a.origin.to_vector()), d), d)
        }
        crate::geometry::Geom::Point(q) => Pose {
            origin: v(q.to_vector()),
            ..Pose::IDENTITY
        },
        crate::geometry::Geom::Curve(_) => unreachable!("a datum is no curve"),
    })
}

/// Why a connector's entity gave no frame: the code, the message, and
/// for `reference_split` its reason and where the entity went.
struct Miss {
    code: Code,
    message: String,
    split: Option<(&'static str, crate::reference::Trail)>,
}

impl Miss {
    fn new(code: Code, message: String) -> Miss {
        Miss {
            code,
            message,
            split: None,
        }
    }
}

/// Whether entity `e` of `body` is a cylindrical or conical face, whose
/// connector axis has no way of its own (#770).
pub fn axial(body: &Body, e: EntityId) -> bool {
    match e {
        EntityId::Face(f) => matches!(
            body.face(f).and_then(|face| body.surface(face.surface)),
            Some(Surface::Cylinder(_) | Surface::Cone(_))
        ),
        _ => false,
    }
}

/// The frame of the entity `r` names in occurrence `o`, in its part's
/// coordinates, where it went if the connector followed it (a face or
/// edge a later feature of the part split, every piece on the old surface
/// or curve, gives the first piece's frame: `Carrier`, design 447), and
/// whether it is [`axial`].
fn entity(
    o: &Occurrence,
    r: &crate::doc::reference::Reference,
) -> core::result::Result<(Pose, Option<crate::reference::Trail>, bool), Miss> {
    use crate::reference::{Follow, Followed};
    let rev = o.rev.text();
    let Some(s) = o.solids.iter().find(|s| s.founder == r.feature) else {
        return Err(Miss::new(
            Code::ReferenceWrongKind,
            format!(
                "names {}, which founds no solid {} shows at {rev}",
                r.feature, o.part
            ),
        ));
    };
    let (e, followed) = match s.built.body.by_name(r.name) {
        Some(e) => (e, None),
        None => match s.lineage.follow(r.name, Follow::Carrier, &s.built.body) {
            Followed::To(found, t) => (found[0], Some(t)),
            Followed::Gone => {
                return Err(Miss::new(
                    Code::ReferenceUnresolved,
                    format!("is gone from solid {} of {} at {rev}", r.feature, o.part),
                ));
            }
            Followed::Refused(reason, t) => {
                return Err(Miss {
                    code: Code::ReferenceSplit,
                    message: format!(
                        "was split into {} pieces of solid {} of {} at {rev} that no longer lie on its surface or curve: refer to a piece",
                        t.pieces.len(),
                        r.feature,
                        o.part
                    ),
                    split: Some((reason, t)),
                });
            }
        },
    };
    let frame = entity_frame(&s.built.body, e).map_err(|what| {
        Miss::new(
            Code::ConnectorUnsupported,
            format!("is on {what}, which defines no connector frame"),
        )
    })?;
    Ok((frame, followed, axial(&s.built.body, e)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::{Quantity, Unit};
    use ryukei::geom::{Frame, Point3, Vector3};

    fn near(a: [f64; 3], b: [f64; 3]) -> bool {
        (0..3).all(|k| (a[k] - b[k]).abs() < 1e-12)
    }

    fn body_of(f: &crate::doc::files::Feature) -> Body {
        let part = Id::parse("p", "part").unwrap();
        let id = Id::parse("b", "feature").unwrap();
        crate::rebuild::build_feature(&part, &id, f).unwrap().body
    }

    fn primitive(ty: &str, params: serde_json::Value) -> crate::doc::files::Feature {
        let v = serde_json::json!({"format": 1, "kind": "ryucad.feature", "type": ty,
            "params": params,
            "placement": {"origin": ["10 mm", "0 mm", "0 mm"], "z": [0, 0, 1], "x": [1, 0, 0]}});
        crate::doc::files::Feature::from_json(&v, Unit::Mm, &crate::expr::Env::empty()).unwrap()
    }

    #[test]
    fn faces_edges_and_vertices_define_frames() {
        // A 20 x 10 x 5 mm box with its corner at x = 10 mm.
        let b = body_of(&primitive(
            "box",
            serde_json::json!({"x": 20, "y": 10, "z": 5}),
        ));
        let mut planes = 0;
        for fid in b.faces() {
            let face = b.face(fid).unwrap();
            let f = entity_frame(&b, EntityId::Face(fid)).unwrap();
            assert!(f.skew() < 1e-15);
            if let Some(Surface::Plane(_)) = b.surface(face.surface) {
                planes += 1;
            }
            // The top's outward normal is up; its origin is over the part's.
            if near(f.axis(2), [0.0, 0.0, 1.0]) {
                assert!(near(f.origin, [0.0, 0.0, 0.005]));
                assert!(near(f.axis(0), [1.0, 0.0, 0.0]));
            }
            // A side facing x: x can't be the part's x, so it is its y.
            if near(f.axis(2), [1.0, 0.0, 0.0]) {
                assert!(near(f.origin, [0.03, 0.0, 0.0]));
                assert!(near(f.axis(0), [0.0, 1.0, 0.0]));
            }
        }
        assert_eq!(planes, 6);
        for eid in b.edges() {
            let f = entity_frame(&b, EntityId::Edge(eid)).unwrap();
            // The foot of the origin on the edge's line is on the line.
            assert!(dot(f.origin, f.axis(2)).abs() < 1e-15);
        }
        for vid in b.vertices() {
            let v = b.vertex(vid).unwrap();
            let f = entity_frame(&b, EntityId::Vertex(vid)).unwrap();
            assert_eq!(f.origin, [v.point.x, v.point.y, v.point.z]);
            assert_eq!(f.rotation, Pose::IDENTITY.rotation);
        }
        // A cylinder: its side's axis, its rims' circles.
        let c = body_of(&primitive(
            "cylinder",
            serde_json::json!({"radius": 3, "height": 4}),
        ));
        for fid in c.faces() {
            let face = c.face(fid).unwrap();
            let f = entity_frame(&c, EntityId::Face(fid)).unwrap();
            if let Some(Surface::Cylinder(_)) = c.surface(face.surface) {
                assert!(near(f.origin, [0.01, 0.0, 0.0]));
                assert!(near(f.axis(2), [0.0, 0.0, 1.0]));
            }
        }
        for eid in c.edges() {
            // A rim's axis is its circle's, which runs either way.
            let f = entity_frame(&c, EntityId::Edge(eid)).unwrap();
            assert!(near([f.origin[0], f.origin[1], 0.0], [0.01, 0.0, 0.0]));
            assert!((f.axis(2)[2].abs() - 1.0).abs() < 1e-15);
        }
        // A sphere's centre, a torus none.
        let s = body_of(&primitive("sphere", serde_json::json!({"radius": 3})));
        let fid = s.faces().next().unwrap();
        assert!(near(
            entity_frame(&s, EntityId::Face(fid)).unwrap().origin,
            [0.01, 0.0, 0.0]
        ));
        let t = body_of(&primitive(
            "torus",
            serde_json::json!({"major_radius": 5, "minor_radius": 1}),
        ));
        let fid = t.faces().next().unwrap();
        assert_eq!(
            entity_frame(&t, EntityId::Face(fid)),
            Err("a toroidal face")
        );
    }

    #[test]
    fn offsets_move_turn_and_flip_in_the_frames_own_axes() {
        let f = frame_of(
            &Frame::new(
                Point3::new(1.0, 2.0, 3.0),
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
            )
            .unwrap(),
        );
        let q = |s: &str| Quantity::parse(s, Unit::Mm).unwrap();
        let o = Offset {
            origin: Some([q("1"), q("0"), q("2")]),
            turns: vec![crate::doc::mate::Turn {
                about: crate::doc::pattern::OriginAxis::Z,
                angle: Quantity::eval_as("90 deg", crate::units::Field::Angle, &|_| unreachable!())
                    .unwrap(),
            }],
            flip: true,
        };
        let g = offset(&f, &o);
        // Along its x (the world's y) 1 mm, along its z (the world's x) 2 mm.
        assert!(near(g.origin, [1.002, 2.001, 3.0]));
        // Turned a quarter about z, its x is its old y; flipped, z reverses.
        assert!(near(g.axis(0), f.axis(1)));
        assert!(near(g.axis(2), f.axis(2).map(|c| -c)));
        assert!(g.skew() < 1e-15);
        assert_eq!(offset(&f, &Offset::NONE), f);
    }

    #[test]
    fn turns_compose_in_the_frames_own_axes_and_quarter_turns_are_exact() {
        use crate::doc::mate::Turn;
        use crate::doc::pattern::OriginAxis;
        let angle = |s: &str| {
            Quantity::eval_as(s, crate::units::Field::Angle, &|_| unreachable!()).unwrap()
        };
        let turn = |about, s: &str| Turn {
            about,
            angle: angle(s),
        };
        let turned = |turns: Vec<Turn>| Offset {
            turns,
            ..Offset::NONE
        };
        let f = Pose {
            origin: [1.0, 2.0, 3.0],
            ..Pose::IDENTITY
        };
        // A quarter turn about y: z onto the old x, x onto the old -z, exactly.
        let g = offset(&f, &turned(vec![turn(OriginAxis::Y, "90 deg")]));
        assert_eq!(g.axis(2), [1.0, 0.0, 0.0]);
        assert_eq!(g.axis(0), [0.0, 0.0, -1.0]);
        assert_eq!(g.axis(1), [0.0, 1.0, 0.0]);
        assert_eq!(g.origin, f.origin);
        // About x three quarters: y onto the old -z, exactly.
        let g = offset(&f, &turned(vec![turn(OriginAxis::X, "270 deg")]));
        assert_eq!(g.axis(1), [0.0, 0.0, -1.0]);
        assert_eq!(g.axis(2), [0.0, 1.0, 0.0]);
        // In order, each about the frame as turned so far: after y, the
        // frame's x is the old -z, and a quarter about it takes z (the old
        // x) onto the old -y.
        let yx = offset(
            &f,
            &turned(vec![
                turn(OriginAxis::Y, "90 deg"),
                turn(OriginAxis::X, "90 deg"),
            ]),
        );
        assert_eq!(yx.axis(2), [0.0, -1.0, 0.0]);
        let xy = offset(
            &f,
            &turned(vec![
                turn(OriginAxis::X, "90 deg"),
                turn(OriginAxis::Y, "90 deg"),
            ]),
        );
        assert_ne!(xy.axis(2), yx.axis(2));
        // Any other angle about x, through the rotation, unit and square.
        let g = offset(&f, &turned(vec![turn(OriginAxis::X, "30 deg")]));
        assert!(g.skew() < 1e-15);
        assert!(near(g.axis(2), [0.0, -0.5, ryukei::math::sqrt(3.0) / 2.0]));
        // A turn about z is computed as `rotate` always was.
        let z = offset(&f, &turned(vec![turn(OriginAxis::Z, "90 deg")]));
        let old = f.then_after(&pose(&Rigid::rotation(
            ryukei::geom::UnitVector3::Z,
            angle("90 deg").radians(),
        )));
        assert_eq!(z.rotation, old.rotation);
    }

    #[test]
    fn a_frame_brought_onto_x_or_y_is_exact() {
        use crate::doc::pattern::OriginAxis;
        let f = Pose::from_axes(
            [1.0, 2.0, 3.0],
            [0.0, 1.0, 0.0],
            [-1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
        );
        let x = onto_axis(&f, OriginAxis::X);
        assert_eq!(x.axis(2), f.axis(0));
        assert_eq!((x.axis(0), x.axis(1)), ([0.0, 0.0, -1.0], f.axis(1)));
        let y = onto_axis(&f, OriginAxis::Y);
        assert_eq!(y.axis(2), f.axis(1));
        assert_eq!((y.axis(0), y.axis(1)), (f.axis(0), [0.0, 0.0, -1.0]));
        assert_eq!(onto_axis(&f, OriginAxis::Z), f);
        for g in [x, y] {
            assert_eq!(g.origin, f.origin);
            assert_eq!(g.skew(), 0.0);
        }
    }

    #[test]
    fn solved_origins_are_written_at_the_nanometre_they_round_to() {
        // #1448's and #1461's values (Newton's residue, 6e-15 m and 8e-16 m
        // off), and one that is no nanometre and stays as it is.
        let p = Pose {
            rotation: Pose::IDENTITY.rotation,
            origin: [0.288499999999994, -0.0109999999999992, 1.0 / 3.0],
        };
        assert_eq!(doc_pose(&p).origin_m, [0.2885, -0.011, 1.0 / 3.0]);
        // A residue round zero is a plain zero, never -0.
        let z = Pose {
            rotation: Pose::IDENTITY.rotation,
            origin: [-1e-13, 1e-13, 0.0],
        };
        assert_eq!(
            doc_pose(&z).origin_m.map(f64::to_bits),
            [0.0f64.to_bits(); 3]
        );
    }
}
