//! The greatest distance between two entities (design 1087, ryucad 35.D),
//! certified.
//!
//! Closed forms first, exact up to rounding: between two polytope-like
//! entities (vertices, straight edges, planar faces with straight edges,
//! bodies of them) the farthest pair is a pair of their vertices, since
//! `|x − y|` is convex in both; a vertex against a circle edge or a sphere
//! face is its farthest point round it where that lies in the entity.
//!
//! Otherwise both are meshed as [`super::distance`] meshes them. The
//! farthest pair of mesh corners, found best first over box trees, plus
//! both chords and tolerances, bounds the distance from above. That pair
//! lifted onto the entities and pushed apart by alternating Newton steps
//! is a pair of their points, a bound from below and the value. The chord
//! is cut by four until the gap is within `DistanceOptions::tolerance`.

#[allow(unused_imports)]
use super::distance::{At, Hint, ROUNDS, Side, mesh_of};
use super::extent::edge_points;
#[allow(unused_imports)]
use super::prims::Prim;
use super::{Distance, DistanceOptions, Entity, Value};
use crate::Error;
use crate::MeasureError;
#[allow(unused_imports)]
use crate::geom::{Curve, Point2, Point3, Rigid, Surface, Vector3};
use crate::intersect::{Place, point_in_face};
#[allow(unused_imports)]
use crate::tol::LINEAR_RESOLUTION;
use crate::topo::{Body, FaceId, VertexId};
use crate::work::{Meter, Work};

/// The greatest distance between `a`'s entity and `b`'s, each placed by
/// its `Rigid`, and the farthest points. See the module documentation.
pub fn farthest(
    a: (&Body, Entity, &Rigid),
    b: (&Body, Entity, &Rigid),
    opts: &DistanceOptions,
) -> Result<Distance, Error> {
    farthest_with(a, b, opts, &Work::unlimited())
}

/// [`farthest`] under `work`.
pub fn farthest_with(
    a: (&Body, Entity, &Rigid),
    b: (&Body, Entity, &Rigid),
    opts: &DistanceOptions,
    work: &Work,
) -> Result<Distance, Error> {
    crate::work::run(work, |m| farthest_in(a, b, opts, m))
}

fn farthest_in(
    a: (&Body, Entity, &Rigid),
    b: (&Body, Entity, &Rigid),
    opts: &DistanceOptions,
    meter: &Meter,
) -> Result<Distance, Error> {
    let (a, b) = (Side::new(a)?, Side::new(b)?);
    if let (Some(pa), Some(pb)) = (polytope(&a), polytope(&b)) {
        return Ok(best_pair(&pa, &pb));
    }
    if let Some(d) = round(&a, &b) {
        return Ok(d);
    }
    if let Some(d) = round(&b, &a) {
        return Ok(Distance {
            points: [d.points[1], d.points[0]],
            ..d
        });
    }
    if opts.closed_only {
        return Err(MeasureError::Unsupported.into());
    }
    meshed(&a, &b, opts, meter)
}

/// The vertices of a polytope-like entity, placed: where every edge is a
/// line and every face a plane. `None` otherwise.
fn polytope(s: &Side<'_>) -> Option<Vec<Point3>> {
    let b = s.body;
    let straight = |e| matches!(b.curves[b.edges[e].curve], Curve::Line(_));
    let mut vs: Vec<VertexId> = Vec::new();
    let face = |f: FaceId, vs: &mut Vec<VertexId>| -> Option<()> {
        if !matches!(b.surfaces[b.faces[f].surface], Surface::Plane(_)) {
            return None;
        }
        for l in b.face_loops(f) {
            for fin in b.loop_fins(l) {
                let e = b.fins[fin].edge;
                if !straight(e) {
                    return None;
                }
                vs.extend([b.edges[e].start, b.edges[e].end]);
            }
        }
        Some(())
    };
    match s.entity {
        Entity::Vertex(v) => vs.push(v),
        Entity::Edge(e) => {
            if !straight(e) {
                return None;
            }
            vs.extend([b.edges[e].start, b.edges[e].end]);
        }
        Entity::Face(f) => face(f, &mut vs)?,
        Entity::Body => {
            for f in b.faces() {
                face(f, &mut vs)?;
            }
        }
    }
    vs.sort_unstable();
    vs.dedup();
    Some(
        vs.into_iter()
            .map(|v| s.world(b.vertices[v].point))
            .collect(),
    )
}

/// The farthest pair between two point lists, the first on a tie: exact.
fn best_pair(a: &[Point3], b: &[Point3]) -> Distance {
    let mut best = (f64::NEG_INFINITY, a[0], b[0]);
    for p in a {
        for q in b {
            let d = p.distance(*q);
            if d > best.0 {
                best = (d, *p, *q);
            }
        }
    }
    Distance {
        distance: Value::Exact(best.0),
        points: [best.1, best.2],
    }
}

/// A vertex `a` against a circle edge or a sphere face `b`: the farthest
/// point round it, where it lies in `b`.
fn round(a: &Side<'_>, b: &Side<'_>) -> Option<Distance> {
    let Entity::Vertex(v) = a.entity else {
        return None;
    };
    let p = a.world(a.body.vertices[v].point);
    let q = b.local(p);
    let body = b.body;
    let far = match b.entity {
        Entity::Edge(e) => match &body.curves[body.edges[e].curve] {
            // |C − q|² peaks where C · (o − q) does: o and r fixed.
            Curve::Circle(k) => {
                let o = k.frame().origin();
                edge_points(body, e, o - q)?
                    .into_iter()
                    .max_by(|x, y| x.distance(q).total_cmp(&y.distance(q)))?
            }
            _ => return None,
        },
        Entity::Face(f) => match &body.surfaces[body.faces[f].surface] {
            sf @ Surface::Sphere(k) => {
                let c = sf.frame()?.origin();
                let away = (c - q).normalize()?.get();
                let x = c + away * k.radius();
                let (u, w) = body.surfaces[body.faces[f].surface].project(x).param;
                matches!(
                    point_in_face(body, f, Point2::new(u, w)),
                    Ok(Place::Inside | Place::OnEdge(_) | Place::OnVertex(_))
                )
                .then_some(x)?
            }
            _ => return None,
        },
        Entity::Body => {
            // A body of one sphere face.
            let mut faces = body.faces();
            let f = faces.next()?;
            if faces.next().is_some() {
                return None;
            }
            let s = Side {
                entity: Entity::Face(f),
                ..*b
            };
            return round(a, &s);
        }
        Entity::Vertex(_) => return None,
    };
    let x = b.world(far);
    Some(Distance {
        distance: Value::Exact(p.distance(x)),
        points: [p, x],
    })
}

/// Until Task 6: nothing is meshed yet.
fn meshed(_: &Side<'_>, _: &Side<'_>, _: &DistanceOptions, _: &Meter) -> Result<Distance, Error> {
    Err(MeasureError::Unsupported.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Vector3;
    use crate::name::OpKey;
    use crate::primitive;

    fn at(x: f64, y: f64, z: f64) -> Rigid {
        Rigid::translation(Vector3::new(x, y, z))
    }

    #[test]
    fn polytopes_vertices_and_a_ball_are_exact() {
        let o = DistanceOptions::default();
        let (block, _) = primitive::block(OpKey(1), 1.0, 2.0, 3.0, &Rigid::IDENTITY).unwrap();
        // Two blocks: the farthest pair is a pair of corners.
        let d = farthest(
            (&block, Entity::Body, &Rigid::IDENTITY),
            (&block, Entity::Body, &at(5.0, 0.0, 0.0)),
            &o,
        )
        .unwrap();
        let mut best = 0.0f64;
        for v in block.vertices() {
            for w in block.vertices() {
                let p = block.vertices[v].point;
                let q = at(5.0, 0.0, 0.0).apply_point(block.vertices[w].point);
                best = best.max(p.distance(q));
            }
        }
        assert_eq!(d.distance, Value::Exact(best));
        assert!((d.points[0].distance(d.points[1]) - best).abs() <= 1e-12);
        // A vertex and a ball: through the centre, the radius further.
        let (ball, _) = primitive::sphere(OpKey(2), 0.5, &Rigid::IDENTITY).unwrap();
        let v = block.vertices().next().unwrap();
        let p = block.vertices[v].point;
        let d = farthest(
            (&block, Entity::Vertex(v), &at(3.0, 0.0, 0.0)),
            (&ball, Entity::Body, &Rigid::IDENTITY),
            &o,
        )
        .unwrap();
        let want = at(3.0, 0.0, 0.0).apply_point(p).to_vector().length() + 0.5;
        assert!(
            matches!(d.distance, Value::Exact(x) if (x - want).abs() <= 1e-12),
            "{d:?}"
        );
        // Closed forms only refuses a pair it would mesh.
        let only = DistanceOptions {
            closed_only: true,
            ..o
        };
        assert!(
            farthest(
                (&ball, Entity::Body, &Rigid::IDENTITY),
                (&ball, Entity::Body, &at(3.0, 0.0, 0.0)),
                &only
            )
            .is_err()
        );
    }
}
