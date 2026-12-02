//! The extent of an entity along a direction (design 1087, ryucad 35.D):
//! the least and the greatest of `p · d` over its points, each certified.
//!
//! Closed forms first, exact up to rounding: a vertex; a line, circle or
//! ellipse edge (its ends, and the points where its tangent is square to
//! `d` inside the edge); a face whose edges all have closed forms and whose
//! surface is a plane, cylinder or cone (a linear function's extremes on
//! those lie on the boundary, since it is linear along every ruling), or a
//! sphere or torus (with the points where the normal is parallel to `d`,
//! where they lie in the face); a body whose faces all have them.
//!
//! Otherwise the entity is meshed as [`super::distance`] meshes it. Every
//! face lies within the chord of its triangles both ways, so the mesh's
//! extreme corner plus the chord and the tolerances bounds the true extreme
//! from outside. That corner, lifted onto the entity and moved up its own
//! support function by Newton's method, is a point of the entity, whose
//! value bounds it from inside. The value is the inside one and its bound
//! the gap; the chord is cut by four until the gap is within the tolerance.

use super::Entity;
use super::Value;
#[allow(unused_imports)]
use super::distance::{At, Hint, ROUNDS, Side, mesh_of};
#[allow(unused_imports)]
use super::prims::Prim;
use crate::Error;
use crate::MeasureError;
use crate::geom::{Curve, Point2, Point3, Rigid, Surface, UnitVector3, Vector3};
use crate::intersect::{Place, point_in_face};
#[allow(unused_imports)]
use crate::tol::LINEAR_RESOLUTION;
use crate::topo::{Body, EdgeId, FaceId};
use crate::work::{Meter, Work};

/// How closely [`extent`] works.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExtentOptions {
    /// The bound to reach, relative to the entity's size.
    pub tolerance: f64,
    /// Closed forms only: anything that would be meshed is `Unsupported`.
    pub closed_only: bool,
}

impl Default for ExtentOptions {
    fn default() -> Self {
        Self {
            tolerance: 1e-4,
            closed_only: false,
        }
    }
}

/// The least and the greatest of `p · d` over an entity, placed, and a
/// point of it reaching each.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Extent {
    pub min: Value,
    pub max: Value,
    pub points: [Point3; 2],
}

/// The extent of `e`'s entity along `d`, placed by its `Rigid`.
pub fn extent(
    e: (&Body, Entity, &Rigid),
    d: UnitVector3,
    opts: &ExtentOptions,
) -> Result<Extent, Error> {
    extent_with(e, d, opts, &Work::unlimited())
}

/// [`extent`] under `work`: `Cancelled` or `BudgetExceeded` when it stops.
pub fn extent_with(
    e: (&Body, Entity, &Rigid),
    d: UnitVector3,
    opts: &ExtentOptions,
    work: &Work,
) -> Result<Extent, Error> {
    crate::work::run(work, |m| extent_in(e, d, opts, m))
}

fn dot(p: Point3, d: Vector3) -> f64 {
    p.x * d.x + p.y * d.y + p.z * d.z
}

fn extent_in(
    e: (&Body, Entity, &Rigid),
    d: UnitVector3,
    opts: &ExtentOptions,
    meter: &Meter,
) -> Result<Extent, Error> {
    let s = Side::new(e)?;
    // The direction in the body's own frame, where its geometry is.
    let local = s.inverse.apply_vector(d.get());
    if let Some(points) = closed(&s, local) {
        let world: Vec<Point3> = points.into_iter().map(|p| s.world(p)).collect();
        let dv = d.get();
        let (mut lo, mut hi) = (0, 0);
        for (i, p) in world.iter().enumerate() {
            if dot(*p, dv) < dot(world[lo], dv) {
                lo = i;
            }
            if dot(*p, dv) > dot(world[hi], dv) {
                hi = i;
            }
        }
        let Some((&a, &b)) = world.get(lo).zip(world.get(hi)) else {
            return Err(MeasureError::Unsupported.into());
        };
        return Ok(Extent {
            min: Value::Exact(dot(a, dv)),
            max: Value::Exact(dot(b, dv)),
            points: [a, b],
        });
    }
    if opts.closed_only {
        return Err(MeasureError::Unsupported.into());
    }
    meshed(&s, d.get(), opts, meter)
}

/// The points among which the entity's extremes along `d` (its own frame)
/// lie, where closed forms give them all.
fn closed(s: &Side<'_>, d: Vector3) -> Option<Vec<Point3>> {
    let b = s.body;
    match s.entity {
        Entity::Vertex(v) => Some(vec![b.vertices[v].point]),
        Entity::Edge(e) => edge_points(b, e, d),
        Entity::Face(f) => face_points(b, f, d),
        Entity::Body => {
            let mut out = Vec::new();
            for f in b.faces() {
                out.extend(face_points(b, f, d)?);
            }
            Some(out)
        }
    }
}

/// `t` moved by whole turns to the first value at or after `t0`.
fn into(t: f64, t0: f64) -> f64 {
    let tau = core::f64::consts::TAU;
    t + ((t0 - t) / tau).ceil() * tau
}

/// A line, circle or ellipse edge's candidates along `d`: its ends, and
/// the points where its tangent is square to `d` inside the edge.
pub(super) fn edge_points(b: &Body, e: EdgeId, d: Vector3) -> Option<Vec<Point3>> {
    let edge = &b.edges[e];
    let c = &b.curves[edge.curve];
    let [t0, t1] = edge.interval;
    let mut ts = vec![t0, t1];
    // C(t) = o + a cos t x + b sin t y.
    let (frame, a, r) = match c {
        Curve::Line(_) => return Some(ts.iter().map(|t| c.point(*t)).collect()),
        Curve::Circle(k) => (*k.frame(), k.radius(), k.radius()),
        Curve::Ellipse(k) => (*k.frame(), k.major(), k.minor()),
        _ => return None,
    };
    let (xd, yd) = (frame.x().get().dot(d), frame.y().get().dot(d));
    if xd != 0.0 || yd != 0.0 {
        // C'(t) · d = 0 where tan t = (b y·d) / (a x·d).
        let t = crate::math::atan2(r * yd, a * xd);
        for k in [t, t + core::f64::consts::PI] {
            let k = into(k, t0);
            if k > t0 && k < t1 {
                ts.push(k);
            }
        }
    }
    Some(ts.iter().map(|t| c.point(*t)).collect())
}

/// A face's candidates along `d`: its edges', and where its surface's
/// normal is parallel to `d` inside the face (none on a plane, cylinder or
/// cone: along a ruling `p · d` is linear, so it peaks on the boundary).
/// `None` where an edge or the surface has no closed form, or where
/// containment stays uncertain.
fn face_points(b: &Body, f: FaceId, d: Vector3) -> Option<Vec<Point3>> {
    let mut out = Vec::new();
    for l in b.face_loops(f) {
        for fin in b.loop_fins(l) {
            out.extend(edge_points(b, b.fins[fin].edge, d)?);
        }
    }
    let s = &b.surfaces[b.faces[f].surface];
    let inside = |p: Point3| -> Option<bool> {
        let (u, v) = s.project(p).param;
        match point_in_face(b, f, Point2::new(u, v)) {
            Ok(Place::Inside | Place::OnEdge(_) | Place::OnVertex(_)) => Some(true),
            Ok(_) => Some(false),
            Err(_) => None,
        }
    };
    let critical = match s {
        Surface::Plane(_) | Surface::Cylinder(_) | Surface::Cone(_) => Vec::new(),
        Surface::Sphere(k) => {
            let n = d.normalize()?.get();
            let c = s.frame()?.origin();
            vec![c + n * k.radius(), c - n * k.radius()]
        }
        Surface::Torus(k) => torus_points(k, s.frame()?, d)?,
        _ => return None,
    };
    for p in critical {
        if inside(p)? {
            out.push(p);
        }
    }
    Some(out)
}

/// Where a torus's outward normal is parallel to `d`: four points, or the
/// two crest circles' points at θ = 0 when `d` is along the axis (a crest
/// circle the face holds whole contains that point; one the boundary
/// crosses reaches its value on the boundary too).
fn torus_points(
    k: &crate::geom::Torus,
    fr: &crate::geom::Frame,
    d: Vector3,
) -> Option<Vec<Point3>> {
    let (x, y, z) = (fr.x().get(), fr.y().get(), fr.z().get());
    let n = d.normalize()?.get();
    let (dx, dy, dz) = (n.dot(x), n.dot(y), n.dot(z));
    let dr = (dx * dx + dy * dy).sqrt();
    let pi = core::f64::consts::PI;
    // The point at θ with (cos φ, sin φ) = (c, s).
    let at = |c: f64, s: f64, t: f64| {
        let (st, ct) = crate::math::sin_cos(t);
        fr.origin() + (x * ct + y * st) * (k.major() + k.minor() * c) + z * (k.minor() * s)
    };
    Some(if dr > 0.0 {
        let t0 = crate::math::atan2(dy, dx);
        vec![
            at(dr, dz, t0),
            at(-dr, dz, t0 + pi),
            at(-dr, -dz, t0),
            at(dr, -dz, t0 + pi),
        ]
    } else {
        vec![at(0.0, 1.0, 0.0), at(0.0, -1.0, 0.0)]
    })
}

/// Until Task 4: nothing is meshed yet.
fn meshed(_: &Side<'_>, _: Vector3, _: &ExtentOptions, _: &Meter) -> Result<Extent, Error> {
    Err(MeasureError::Unsupported.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Vector3;
    use crate::name::OpKey;
    use crate::primitive;

    fn unit(x: f64, y: f64, z: f64) -> UnitVector3 {
        Vector3::new(x, y, z).normalize().unwrap()
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() <= 1e-12
    }

    #[test]
    fn a_vertex_and_straight_and_circular_edges_are_exact() {
        let (rod, _) = primitive::cylinder(OpKey(1), 0.5, 3.0, &Rigid::IDENTITY).unwrap();
        let o = ExtentOptions::default();
        let x = unit(1.0, 0.0, 0.0);
        for v in rod.vertices() {
            let e = extent((&rod, Entity::Vertex(v), &Rigid::IDENTITY), x, &o).unwrap();
            let p = rod.vertices[v].point;
            assert_eq!((e.min, e.max), (Value::Exact(p.x), Value::Exact(p.x)));
        }
        // The rims: ±r along x wherever the circle runs; the seam: one x.
        let mut rims = 0;
        for edge in rod.edges() {
            let e = extent((&rod, Entity::Edge(edge), &Rigid::IDENTITY), x, &o).unwrap();
            assert!(
                matches!((e.min, e.max), (Value::Exact(_), Value::Exact(_))),
                "{e:?}"
            );
            if matches!(rod.curves[rod.edges[edge].curve], Curve::Circle(_)) {
                assert!(
                    close(e.min.value(), -0.5) && close(e.max.value(), 0.5),
                    "{e:?}"
                );
                rims += 1;
            }
        }
        assert_eq!(rims, 2);
        // Placed: moved with the body.
        let place = Rigid::translation(Vector3::new(2.0, 0.0, 0.0));
        let edge = rod
            .edges()
            .find(|&e| matches!(rod.curves[rod.edges[e].curve], Curve::Circle(_)))
            .unwrap();
        let e = extent((&rod, Entity::Edge(edge), &place), x, &o).unwrap();
        assert!(
            close(e.min.value(), 1.5) && close(e.max.value(), 2.5),
            "{e:?}"
        );
        // The points reached are on the rim and give the values.
        assert!(close(e.points[1].x, 2.5) && close(e.points[0].x, 1.5));
    }

    #[test]
    fn analytic_faces_and_bodies_are_exact() {
        let o = ExtentOptions::default();
        let x = unit(1.0, 0.0, 0.0);
        let z = unit(0.0, 0.0, 1.0);
        let slant = unit(1.0, 0.0, 1.0);
        let place = Rigid::IDENTITY;
        let exact = |body: &Body, d: UnitVector3, lo: f64, hi: f64| {
            let e = extent((body, Entity::Body, &place), d, &o).unwrap();
            assert!(
                matches!((e.min, e.max), (Value::Exact(_), Value::Exact(_))),
                "{e:?}"
            );
            assert!(
                close(e.min.value(), lo) && close(e.max.value(), hi),
                "{e:?} vs {lo} {hi}"
            );
        };
        let (block, _) = primitive::block(OpKey(1), 2.0, 3.0, 4.0, &place).unwrap();
        let corners: Vec<f64> = block
            .vertices()
            .map(|v| dot(block.vertices[v].point, slant.get()))
            .collect();
        let lo = corners.iter().copied().fold(f64::INFINITY, f64::min);
        let hi = corners.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        exact(&block, slant, lo, hi);
        let (rod, _) = primitive::cylinder(OpKey(2), 0.5, 3.0, &place).unwrap();
        exact(&rod, x, -0.5, 0.5);
        exact(&rod, z, 0.0, 3.0);
        exact(&rod, slant, -0.5 / 2f64.sqrt(), 3.5 / 2f64.sqrt());
        let (ball, _) = primitive::sphere(OpKey(3), 0.5, &place).unwrap();
        exact(&ball, slant, -0.5, 0.5);
        let (ring, _) = primitive::torus(OpKey(4), 2.0, 0.5, &place).unwrap();
        exact(&ring, x, -2.5, 2.5);
        exact(&ring, z, -0.5, 0.5);
        let (cone, _) = primitive::cone(OpKey(5), 1.0, 2.0, &place).unwrap();
        exact(&cone, x, -1.0, 1.0);
        // A face alone: the block's faces each reach their own box.
        for f in block.faces() {
            let e = extent((&block, Entity::Face(f), &place), x, &o).unwrap();
            assert!(matches!(e.max, Value::Exact(_)));
        }
    }
}
