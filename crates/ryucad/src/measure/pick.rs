//! `measure`'s picks (design 1087): a reference, a snap point on one,
//! where two entities meet, or a free point.

use super::{Located, locate};
use crate::error::{Code, Error, Result};
use crate::rebuild::Built;
use crate::session::Session;
use crate::units::{Quantity, Unit};
use ryukei::geom::{Curve, Point2, Point3, Rigid, Surface};
use ryukei::measure::{self as kernel, Entity, Value as Measured};
use ryukei::topo::Body;
use serde_json::{Value, json};
use std::sync::{Arc, OnceLock};

/// A point on an entity a pick names.
#[derive(Clone, Debug, PartialEq)]
pub enum Snap {
    /// An arc's, circle's or sphere's centre; a cylinder's axis point.
    Centre,
    /// An edge's middle, by length.
    Mid,
    Start,
    End,
    /// A circle's points at 0°, 90°, 180°, 270° from its own x.
    Quadrant(u8),
    /// A point on the entity: these quantities, projected onto it.
    Point([Value; 3]),
}

impl Snap {
    pub fn name(&self) -> &'static str {
        match self {
            Snap::Centre => "centre",
            Snap::Mid => "mid",
            Snap::Start => "start",
            Snap::End => "end",
            Snap::Quadrant(_) => "quadrant",
            Snap::Point(_) => "point",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Pick {
    Ref(String),
    At {
        reference: String,
        snap: Snap,
    },
    /// Where two entities meet.
    Meet([String; 2]),
    /// A free point in the shown model's frame, as quantities.
    Free([Value; 3]),
}

fn bad(why: impl Into<String>, v: &Value) -> Error {
    Error::new(Code::InvalidParam, why).with("pick", v)
}

impl Pick {
    pub fn parse(v: &Value) -> Result<Pick> {
        if let Some(r) = v.as_str() {
            return Ok(Pick::Ref(r.to_owned()));
        }
        let triple = |p: &Value| -> Result<[Value; 3]> {
            let a = p
                .as_array()
                .filter(|a| a.len() == 3)
                .ok_or_else(|| bad("a point is three quantities", v))?;
            Ok([a[0].clone(), a[1].clone(), a[2].clone()])
        };
        if let Some(m) = v.get("intersection") {
            let pair = m
                .as_array()
                .filter(|a| a.len() == 2)
                .and_then(|a| Some([a[0].as_str()?.to_owned(), a[1].as_str()?.to_owned()]))
                .ok_or_else(|| bad("intersection is two references", v))?;
            return Ok(Pick::Meet(pair));
        }
        if let Some(r) = v.get("ref").and_then(Value::as_str) {
            let snap = match v.get("at").and_then(Value::as_str) {
                None => return Ok(Pick::Ref(r.to_owned())),
                Some("centre") => Snap::Centre,
                Some("mid") => Snap::Mid,
                Some("start") => Snap::Start,
                Some("end") => Snap::End,
                Some("quadrant") => Snap::Quadrant(
                    v["n"]
                        .as_u64()
                        .filter(|n| *n < 4)
                        .ok_or_else(|| bad("a quadrant's n is 0 to 3", v))?
                        as u8,
                ),
                Some("point") => Snap::Point(triple(&v["point"])?),
                Some(other) => {
                    return Err(bad(
                        format!(
                            "unknown snap {other:?}: centre, mid, start, end, quadrant or point"
                        ),
                        v,
                    ));
                }
            };
            return Ok(Pick::At {
                reference: r.to_owned(),
                snap,
            });
        }
        if let Some(p) = v.get("point") {
            return Ok(Pick::Free(triple(p)?));
        }
        Err(bad(
            "a pick is a reference, {ref, at}, {intersection: [a, b]} or {point: [x, y, z]}",
            v,
        ))
    }

    pub fn to_json(&self) -> Value {
        match self {
            Pick::Ref(r) => json!(r),
            Pick::At {
                reference,
                snap: Snap::Quadrant(n),
            } => {
                json!({"ref": reference, "at": "quadrant", "n": n})
            }
            Pick::At {
                reference,
                snap: Snap::Point(p),
            } => {
                json!({"ref": reference, "at": "point", "point": p})
            }
            Pick::At { reference, snap } => json!({"ref": reference, "at": snap.name()}),
            Pick::Meet([a, b]) => json!({"intersection": [a, b]}),
            Pick::Free(p) => json!({"point": p}),
        }
    }

    /// The reference it names, if one.
    pub fn reference(&self) -> Option<&str> {
        match self {
            Pick::Ref(r) | Pick::At { reference: r, .. } => Some(r),
            _ => None,
        }
    }
}

/// What a measure holds of a placed entity: a built solid's, or the probe
/// vertex a point is measured as.
#[derive(Clone)]
pub enum Holder {
    Built(Arc<Built>),
    Probe(Arc<Body>),
}

impl Holder {
    pub fn body(&self) -> &Body {
        match self {
            Holder::Built(b) => &b.body,
            Holder::Probe(b) => b,
        }
    }
}

/// One placed entity.
#[derive(Clone)]
pub struct Side {
    pub holder: Holder,
    pub entity: Entity,
    pub pose: Rigid,
    /// `face`, `edge`, `vertex`, `solid`, `occurrence` or `point`.
    pub kind: &'static str,
}

impl Side {
    pub fn of(l: &Located) -> Side {
        Side {
            holder: Holder::Built(l.built.clone()),
            entity: l.entity,
            pose: l.pose,
            kind: l.kind,
        }
    }

    pub fn arg(&self) -> (&Body, Entity, &Rigid) {
        (self.holder.body(), self.entity, &self.pose)
    }
}

/// A one-vertex body at the origin, placed at a point to measure a point
/// (as `pattern::fill`'s probe is made).
fn probe(p: Point3) -> Side {
    static BODY: OnceLock<Arc<Body>> = OnceLock::new();
    let body = BODY.get_or_init(|| {
        let mut body = Body::new();
        let plane = body.add_surface(Surface::Plane(ryukei::geom::Plane::new(
            ryukei::geom::Frame::WORLD,
        )));
        let _ = ryukei::euler::mvfs(&mut body, ryukei::name::OpKey(1), Point3::ORIGIN, plane)
            .expect("a vertex at the origin");
        Arc::new(body)
    });
    let v = body.vertices().next().expect("one vertex");
    Side {
        holder: Holder::Probe(body.clone()),
        entity: Entity::Vertex(v),
        pose: Rigid::translation(p.to_vector()),
        kind: "point",
    }
}

/// A pick resolved: what it reaches (its reference's bodies, or a probe at
/// its point), its point when it is one, and the entity and parameter a
/// snap point was taken on (for `along`).
pub struct Resolved {
    pub pick: Pick,
    pub sides: Vec<Side>,
    pub point: Option<Point3>,
    pub on: Option<(Side, Option<f64>)>,
}

fn quantities(q: &[Value; 3], unit: Unit, v: &Value) -> Result<Point3> {
    let mut m = [0.0; 3];
    for (i, x) in q.iter().enumerate() {
        m[i] = Quantity::from_json(x, unit)
            .map_err(|e| e.with("pick", v))?
            .meters();
    }
    Ok(Point3::new(m[0], m[1], m[2]))
}

/// Resolves `pick` in the session's model, lengths in `unit`.
pub fn resolve(s: &mut Session, pick: &Pick, unit: Unit, preview: bool) -> Result<Resolved> {
    let v = pick.to_json();
    Ok(match pick {
        Pick::Ref(r) => {
            let located = locate(s, r)?;
            let point = match located.as_slice() {
                [l] => match l.entity {
                    Entity::Vertex(x) => {
                        l.built.body.vertex(x).map(|v| l.pose.apply_point(v.point))
                    }
                    _ => None,
                },
                _ => None,
            };
            Resolved {
                pick: pick.clone(),
                sides: located.iter().map(Side::of).collect(),
                point,
                on: None,
            }
        }
        Pick::Free(q) => {
            let p = quantities(q, unit, &v)?;
            Resolved {
                pick: pick.clone(),
                sides: vec![probe(p)],
                point: Some(p),
                on: None,
            }
        }
        Pick::At { reference, snap } => {
            let located = locate(s, reference)?;
            let [l] = located.as_slice() else {
                return Err(bad("a snap point is on one face, edge or vertex", &v));
            };
            let (p, t) = snap_point(l, snap, unit, &v)?;
            Resolved {
                pick: pick.clone(),
                sides: vec![probe(p)],
                point: Some(p),
                on: Some((Side::of(l), t)),
            }
        }
        Pick::Meet([a, b]) => {
            let (la, lb) = (locate(s, a)?, locate(s, b)?);
            let ([x], [y]) = (la.as_slice(), lb.as_slice()) else {
                return Err(bad(
                    "a meeting point is of two faces, edges or vertices",
                    &v,
                ));
            };
            let d = kernel::distance(
                Side::of(x).arg(),
                Side::of(y).arg(),
                &kernel::DistanceOptions {
                    closed_only: preview,
                    ..Default::default()
                },
            )
            .map_err(|e| super::modes::failed_or_preview(e, preview).with("entities", [a, b]))?;
            if d.distance != Measured::Exact(0.0) {
                return Err(bad(format!("{a} and {b} don't meet"), &v));
            }
            let p = d.points[0];
            Resolved {
                pick: pick.clone(),
                sides: vec![probe(p)],
                point: Some(p),
                on: None,
            }
        }
    })
}

/// A snap point on `l`, placed, and the edge parameter it is at.
fn snap_point(l: &Located, snap: &Snap, unit: Unit, v: &Value) -> Result<(Point3, Option<f64>)> {
    let body = &l.built.body;
    let place = |p: Point3| l.pose.apply_point(p);
    let none = |what: &str| bad(format!("this {} has no {what}", l.kind), v);
    let gone = || bad("that entity isn't in the model", v);
    match (l.entity, snap) {
        (Entity::Vertex(x), _) => Ok((place(body.vertex(x).ok_or_else(gone)?.point), None)),
        (Entity::Edge(e), _) => {
            let edge = body.edge(e).ok_or_else(gone)?;
            let c = body.curve(edge.curve).ok_or_else(gone)?;
            let [t0, t1] = edge.interval;
            let t = match snap {
                Snap::Start => t0,
                Snap::End => t1,
                Snap::Mid => mid_param(c, [t0, t1]),
                Snap::Centre => {
                    return match c {
                        Curve::Circle(k) => Ok((place(k.frame().origin()), None)),
                        Curve::Ellipse(k) => Ok((place(k.frame().origin()), None)),
                        _ => Err(none("centre")),
                    };
                }
                Snap::Quadrant(n) => {
                    if !matches!(c, Curve::Circle(_) | Curve::Ellipse(_)) {
                        return Err(none("quadrants"));
                    }
                    let tau = core::f64::consts::TAU;
                    let t = f64::from(*n) * core::f64::consts::FRAC_PI_2;
                    let t = t + ((t0 - t) / tau).ceil() * tau;
                    if t > t1 {
                        return Err(bad(format!("quadrant {n} isn't on this arc"), v));
                    }
                    t
                }
                Snap::Point(q) => {
                    let local = l.pose.inverse().apply_point(quantities(q, unit, v)?);
                    c.project(local).param.clamp(t0, t1)
                }
            };
            Ok((place(c.point(t)), Some(t)))
        }
        (Entity::Face(f), Snap::Point(q)) => {
            let s = body
                .face(f)
                .and_then(|x| body.surface(x.surface))
                .ok_or_else(gone)?;
            let local = l.pose.inverse().apply_point(quantities(q, unit, v)?);
            let proj = s.project(local);
            let (u, w) = proj.param;
            match ryukei::intersect::point_in_face(body, f, Point2::new(u, w)) {
                Ok(ryukei::intersect::Place::Outside) | Err(_) => {
                    Err(bad("that point isn't on the face", v))
                }
                Ok(_) => Ok((place(proj.point), None)),
            }
        }
        (Entity::Face(f), Snap::Centre) => {
            let s = body
                .face(f)
                .and_then(|x| body.surface(x.surface))
                .ok_or_else(gone)?;
            match s {
                Surface::Sphere(_)
                | Surface::Cylinder(_)
                | Surface::Cone(_)
                | Surface::Torus(_) => Ok((place(s.frame().expect("analytic").origin()), None)),
                _ => Err(none("centre")),
            }
        }
        (Entity::Face(_), _) => Err(none(snap.name())),
        (Entity::Body, _) => Err(bad(
            "a snap point is on a face, edge or vertex, not a solid",
            v,
        )),
    }
}

/// The parameter halving an edge's length: certified lengths, bisected.
fn mid_param(c: &Curve, [t0, t1]: [f64; 2]) -> f64 {
    if matches!(c, Curve::Line(_) | Curve::Circle(_)) {
        return 0.5 * (t0 + t1);
    }
    let len = |t: f64| kernel::curve_length(c, [t0, t], 1e-9).map_or(0.0, |v| v.value());
    let half = 0.5 * len(t1);
    let (mut lo, mut hi) = (t0, t1);
    for _ in 0..60 {
        let mid = 0.5 * (lo + hi);
        if len(mid) < half {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{call, with_part};

    #[test]
    fn picks_read_and_write_as_the_protocol_has_them() {
        for v in [
            json!("p/b/0123"),
            json!({"ref": "p/b/1", "at": "centre"}),
            json!({"ref": "p/b/1", "at": "mid"}),
            json!({"ref": "p/b/1", "at": "quadrant", "n": 2}),
            json!({"ref": "p/b/1", "at": "point", "point": ["1 mm", 0, 0]}),
            json!({"intersection": ["p/b/1", "p/b/2"]}),
            json!({"point": ["10 mm", "0", 0]}),
        ] {
            assert_eq!(Pick::parse(&v).unwrap().to_json(), v, "{v}");
        }
        assert_eq!(
            Pick::parse(&json!({"ref": "p/b/1"})).unwrap(),
            Pick::Ref("p/b/1".into())
        );
        for bad in [
            json!(3),
            json!({"ref": "p/b/1", "at": "corner"}),
            json!({"ref": "p/b/1", "at": "quadrant", "n": 4}),
            json!({"intersection": ["p/b/1"]}),
            json!({"point": [1, 2]}),
        ] {
            assert_eq!(
                Pick::parse(&bad).unwrap_err().code,
                Code::InvalidParam,
                "{bad}"
            );
        }
    }

    #[test]
    fn snap_points_and_meeting_points_resolve_on_the_entities() {
        let (_dir, mut s) = with_part();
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
            .find(|e| {
                e["curve"]["type"] == "circle"
                    && e["curve"]["frame"]["origin"][2].as_f64() == Some(0.008)
            })
            .map(|e| format!("p/c/{}", e["name"].as_str().unwrap()))
            .unwrap();
        let side = v["bodies"][0]["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["surface"]["type"] == "cylinder")
            .map(|f| format!("p/c/{}", f["name"].as_str().unwrap()))
            .unwrap();
        let at = |s: &mut Session, p: Value| {
            resolve(s, &Pick::parse(&p).unwrap(), Unit::Mm, false)
                .unwrap()
                .point
                .unwrap()
        };
        let close = |p: Point3, q: [f64; 3]| (p - Point3::new(q[0], q[1], q[2])).length() < 1e-12;
        assert!(close(
            at(&mut s, json!({"ref": rim, "at": "centre"})),
            [0.01, 0.0, 0.008]
        ));
        let q = at(&mut s, json!({"ref": rim, "at": "quadrant", "n": 1}));
        assert!(((q - Point3::new(0.01, 0.0, 0.008)).length() - 0.003).abs() < 1e-12);
        assert!(close(
            at(&mut s, json!({"point": ["5 mm", 0, 0]})),
            [0.005, 0.0, 0.0]
        ));
        // A point given near the side lands on it.
        let p = at(
            &mut s,
            json!({"ref": side, "at": "point", "point": ["14 mm", 0, "4 mm"]}),
        );
        assert!(close(p, [0.013, 0.0, 0.004]), "{p:?}");
        // The rim meets the side; the rim's centre is no meeting point.
        let m = at(&mut s, json!({"intersection": [rim, side]}));
        assert!((m.z - 0.008).abs() < 1e-9, "{m:?}");
        // Refusals: a face has no mid; a free point needs three quantities.
        // A preview keeps to closed forms: where they meet would mesh.
        let meet = Pick::parse(&json!({"intersection": [rim, side]})).unwrap();
        let Err(e) = resolve(&mut s, &meet, Unit::Mm, true) else {
            panic!("a preview meshed");
        };
        assert_eq!(
            (e.code, e.details["reason"].as_str()),
            (Code::MeasureFailed, Some("preview"))
        );
        let Err(e) = resolve(
            &mut s,
            &Pick::parse(&json!({"ref": side, "at": "mid"})).unwrap(),
            Unit::Mm,
            false,
        ) else {
            panic!("a face has no mid");
        };
        assert_eq!(e.code, Code::InvalidParam);
    }
}
