//! The minimum distance between two entities, certified.
//!
//! Closed forms come first where both entities are analytic and the
//! surfaces' or lines' own distance (a lower bound for any pair of
//! points on them) is attained inside both: a vertex against a line,
//! circle or analytic face, parallel planes, two lines. Those are exact.
//!
//! Otherwise both entities are meshed by [`crate::mesh::tessellate`],
//! whose pieces lie within the chord (plus the edge tolerances) of the
//! exact geometry, so the nearest pair of pieces, less both slacks, is a
//! lower bound on the distance. That pair's points are lifted onto the
//! exact entities and refined by alternating Newton projections, whose
//! distance is an upper bound. The value is the upper bound and its bound
//! the gap to the lower; the chord is cut by four until the gap is
//! within the tolerance, or the mesh would grow too large.
//!
//! Where the lower bound reaches zero the entities may meet, and that is
//! decided by [`crate::intersect`]: faces by `face_face`, an edge against a
//! face by `curve_surface` and `point_in_face`, and a solid around a
//! point of the other by `point_in_body`, never a sheet. Meeting entities are exactly 0
//! apart; entities the intersectors leave uncertain are `Uncertain`.

use super::Entity;
use super::Value;
use super::prims::{Prim, point_segment, point_triangle};
use super::tree::{Piece, Tree};
use crate::Error;
use crate::MeasureError;
use crate::geom::{Box3, Curve, Point2, Point3, Rigid, Surface};
use crate::intersect::{
    CurveHit, FaceMeet, Failure, Inclusion, Place, curve_surface_in, face_box, face_face_in,
    point_in_body_in, point_in_face,
};
use crate::mesh::{BodyMesh, MeshParams, tessellate_faces_in, tessellate_in};
use crate::tol::{ANGULAR_RESOLUTION, LINEAR_RESOLUTION};
use crate::topo::{Body, EdgeId, FaceId, VertexId};
use crate::work::{Meter, Work};

/// How closely [`distance`] works.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DistanceOptions {
    /// The bound to reach, relative to the size of the box holding both
    /// entities.
    pub tolerance: f64,
    /// Closed forms only: anything that would be meshed is `Unsupported`
    /// (the app's hover preview, design 1087).
    pub closed_only: bool,
    /// A measure whose certified lower bound is beyond this ends there:
    /// the caller only asks what lies within it, and the answer's bound is
    /// as wide as the round that settled it left it (#2286). A pair whose
    /// lower bound isn't beyond it is refined as ever.
    pub clear_of: Option<f64>,
}

impl Default for DistanceOptions {
    fn default() -> Self {
        Self {
            tolerance: 1e-4,
            closed_only: false,
            clear_of: None,
        }
    }
}

/// The distance between two entities and the nearest points of each,
/// placed as the entities were.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Distance {
    pub distance: Value,
    pub points: [Point3; 2],
}

/// Rounds of meshing at a finer chord before the bound is taken as it is.
pub(super) const ROUNDS: usize = 4;

/// The most triangles a measuring mesh may have.
const MAX_TRIANGLES: u64 = 4_000_000;

/// One side of a measure: an entity of a body, placed.
#[derive(Clone, Copy)]
pub(super) struct Side<'a> {
    pub(super) body: &'a Body,
    pub(super) entity: Entity,
    pub(super) place: Rigid,
    pub(super) inverse: Rigid,
}

/// Where a mesh piece came from, to lift its points onto the exact
/// entity.
#[derive(Clone, Copy, Debug)]
pub(super) enum Hint {
    Vertex(VertexId),
    Edge(EdgeId, [f64; 2], [Point3; 2]),
    Face(FaceId, [Point2; 3], [Point3; 3]),
}

/// A point on an entity and where it is in its geometry's parameters:
/// what refinement moves.
#[derive(Clone, Copy, Debug)]
pub(super) enum At {
    Fixed,
    Edge(EdgeId, f64),
    Face(FaceId, Point2),
}

impl<'a> Side<'a> {
    pub(super) fn new((body, entity, place): (&'a Body, Entity, &Rigid)) -> Result<Self, Error> {
        let live = match entity {
            Entity::Vertex(v) => body.vertex(v).is_some(),
            Entity::Edge(e) => body.edge(e).is_some(),
            Entity::Face(f) => body.face(f).is_some(),
            Entity::Body => body.faces().next().is_some(),
        };
        if !live {
            return Err(MeasureError::NotAnEntity.into());
        }
        Ok(Self {
            body,
            entity,
            place: *place,
            inverse: place.inverse(),
        })
    }

    pub(super) fn world(&self, p: Point3) -> Point3 {
        self.place.apply_point(p)
    }

    pub(super) fn local(&self, p: Point3) -> Point3 {
        self.inverse.apply_point(p)
    }

    /// The entity's faces and edges: what its box and tolerances cover.
    fn faces(&self) -> Vec<FaceId> {
        match self.entity {
            Entity::Face(f) => vec![f],
            Entity::Body => self.body.faces().collect(),
            _ => Vec::new(),
        }
    }

    /// A box holding the entity, placed.
    pub(super) fn bbox(&self) -> Box3 {
        let b = self.body;
        let local = match self.entity {
            Entity::Vertex(v) => Box3::from_point(b.vertices[v].point),
            Entity::Edge(e) => {
                let edge = &b.edges[e];
                b.curves[edge.curve].bounds(edge.interval)
            }
            Entity::Face(f) => face_box(b, f),
            Entity::Body => b
                .faces()
                .map(|f| face_box(b, f))
                .reduce(|x, y| x.union(&y))
                .expect("a body with faces"),
        };
        local.transform_rigid(&self.place)
    }

    /// The box of the entity's own mesh, placed: `None` where the mesh holds
    /// none of it.
    fn mesh_box(&self, mesh: Option<&BodyMesh>) -> Option<Box3> {
        let Some(m) = mesh else {
            return Some(self.bbox());
        };
        let of = |i: u32| {
            let p = self.world(m.positions[i as usize]);
            Box3::new(p, p)
        };
        match self.entity {
            Entity::Vertex(_) => Some(self.bbox()),
            Entity::Edge(e) => {
                let p = m.edges.iter().find(|p| p.edge == e)?;
                p.positions
                    .iter()
                    .map(|&i| of(i))
                    .reduce(|x, y| x.union(&y))
            }
            Entity::Face(_) | Entity::Body => m
                .faces
                .iter()
                .filter(|fm| self.entity == Entity::Body || self.entity == Entity::Face(fm.face))
                .flat_map(|fm| &m.triangles[fm.triangles.start as usize..fm.triangles.end as usize])
                .flatten()
                .map(|&k| of(m.corners[k as usize].position))
                .reduce(|x, y| x.union(&y)),
        }
    }

    /// The most a mesh piece may lie from the entity beyond the chord:
    /// the largest tolerance of what it touches.
    pub(super) fn tolerance(&self) -> f64 {
        let b = self.body;
        match self.entity {
            Entity::Vertex(v) => b.vertices[v].tolerance.get(),
            Entity::Edge(e) => {
                let edge = &b.edges[e];
                edge.tolerance
                    .get()
                    .max(b.vertices[edge.start].tolerance.get())
                    .max(b.vertices[edge.end].tolerance.get())
            }
            _ => {
                let edges = b.edges().map(|e| b.edges[e].tolerance.get());
                let vertices = b.vertices().map(|v| b.vertices[v].tolerance.get());
                edges.chain(vertices).fold(LINEAR_RESOLUTION, f64::max)
            }
        }
    }

    /// Each of [`Side::pieces`]' pieces' tolerance, in their order, from
    /// `at`, each mesh position's ([`position_slack`]): the largest of its
    /// corners'. A piece lies within the chord and that of the entity
    /// (#1498): a triangle's inner corners are surface points, and its
    /// boundary corners are its edges' samples, each within its edge's (or
    /// vertex's) tolerance of the surface point at its parameters. Pieces
    /// of a vertex or an edge take the entity's own tolerance.
    pub(super) fn piece_slack(
        &self,
        mesh: Option<&BodyMesh>,
        at: &[f64],
        count: usize,
    ) -> Vec<f64> {
        let Some(m) = mesh else {
            return vec![self.tolerance(); count];
        };
        if !matches!(self.entity, Entity::Face(_) | Entity::Body) {
            return vec![self.tolerance(); count];
        }
        let mut out = Vec::with_capacity(count);
        for f in self.faces() {
            let Some(fm) = m.faces.iter().find(|fm| fm.face == f) else {
                continue;
            };
            for t in &m.triangles[fm.triangles.start as usize..fm.triangles.end as usize] {
                let w = t
                    .iter()
                    .map(|&k| at[m.corners[k as usize].position as usize])
                    .fold(LINEAR_RESOLUTION, f64::max);
                out.push(w);
            }
        }
        debug_assert_eq!(out.len(), count);
        out
    }

    /// The mesh pieces of the entity, placed, and their hints.
    pub(super) fn pieces(&self, mesh: Option<&BodyMesh>) -> (Vec<Piece>, Vec<Hint>) {
        let (mut pieces, mut hints) = (Vec::new(), Vec::new());
        let mut push = |prim: Prim, hint: Hint| {
            pieces.push(Piece {
                prim,
                tag: hints.len() as u32,
            });
            hints.push(hint);
        };
        match self.entity {
            Entity::Vertex(v) => push(
                Prim::Point(self.world(self.body.vertices[v].point)),
                Hint::Vertex(v),
            ),
            Entity::Edge(e) => {
                let m = mesh.expect("an edge is meshed");
                if let Some(p) = m.edges.iter().find(|p| p.edge == e) {
                    for k in 1..p.positions.len() {
                        let local =
                            [p.positions[k - 1], p.positions[k]].map(|i| m.positions[i as usize]);
                        push(
                            Prim::Segment(local.map(|q| self.world(q))),
                            Hint::Edge(e, [p.params[k - 1], p.params[k]], local),
                        );
                    }
                }
            }
            Entity::Face(_) | Entity::Body => {
                let m = mesh.expect("a face is meshed");
                for f in self.faces() {
                    let Some(fm) = m.faces.iter().find(|fm| fm.face == f) else {
                        continue;
                    };
                    for t in &m.triangles[fm.triangles.start as usize..fm.triangles.end as usize] {
                        let c = t.map(|k| m.corners[k as usize]);
                        let local = c.map(|c| m.positions[c.position as usize]);
                        push(
                            Prim::Triangle(local.map(|q| self.world(q))),
                            Hint::Face(f, c.map(|c| c.uv), local),
                        );
                    }
                }
            }
        }
        (pieces, hints)
    }

    /// A point of the entity near the mesh point `x` (placed) of the piece
    /// `hint` describes.
    pub(super) fn lift(&self, x: Point3, hint: Hint) -> (Point3, At) {
        let b = self.body;
        let q = self.local(x);
        match hint {
            Hint::Vertex(v) => (self.world(b.vertices[v].point), At::Fixed),
            Hint::Edge(e, [t0, t1], seg) => {
                let near = point_segment(q, &seg);
                let len = seg[1].distance(seg[0]);
                let s = if len > 0.0 {
                    near.distance(seg[0]) / len
                } else {
                    0.0
                };
                let t = t0 + s * (t1 - t0);
                let edge = &b.edges[e];
                (self.world(b.curves[edge.curve].point(t)), At::Edge(e, t))
            }
            Hint::Face(f, uv, tri) => {
                let near = point_triangle(q, &tri);
                let w = barycentric(near, &tri);
                let p = Point2::new(
                    w[0] * uv[0].x + w[1] * uv[1].x + w[2] * uv[2].x,
                    w[0] * uv[0].y + w[1] * uv[1].y + w[2] * uv[2].y,
                );
                if matches!(
                    point_in_face(b, f, p),
                    Ok(Place::Inside | Place::OnEdge(_) | Place::OnVertex(_))
                ) {
                    let s = &b.surfaces[b.faces[f].surface];
                    (self.world(s.point(p.x, p.y)), At::Face(f, p))
                } else {
                    // Beside the boundary: the nearest corner, a point of
                    // the face's mesh within the tolerance of the face.
                    let k = (0..3)
                        .min_by(|&i, &j| tri[i].distance(q).total_cmp(&tri[j].distance(q)))
                        .expect("three corners");
                    (self.world(tri[k]), At::Fixed)
                }
            }
        }
    }

    /// The point of the entity nearest the placed point `x` that Newton's
    /// method finds from `at`, or `None` where it leaves the entity.
    fn nearer(&self, x: Point3, at: At) -> Option<(Point3, At)> {
        let b = self.body;
        let q = self.local(x);
        match at {
            At::Fixed => None,
            At::Edge(e, t) => {
                let edge = &b.edges[e];
                let c = &b.curves[edge.curve];
                let t = newton_curve(c, q, t, edge.interval);
                Some((self.world(c.point(t)), At::Edge(e, t)))
            }
            At::Face(f, uv) => {
                let s = &b.surfaces[b.faces[f].surface];
                let uv = newton_surface(s, q, uv)?;
                matches!(
                    point_in_face(b, f, uv),
                    Ok(Place::Inside | Place::OnEdge(_) | Place::OnVertex(_))
                )
                .then(|| (self.world(s.point(uv.x, uv.y)), At::Face(f, uv)))
            }
        }
    }

    /// A point of the entity, placed: for containment.
    fn some_point(&self, mesh: Option<&BodyMesh>) -> Option<Point3> {
        let b = self.body;
        match self.entity {
            Entity::Vertex(v) => Some(self.world(b.vertices[v].point)),
            Entity::Edge(e) => {
                let edge = &b.edges[e];
                let t = 0.5 * (edge.interval[0] + edge.interval[1]);
                Some(self.world(b.curves[edge.curve].point(t)))
            }
            // A corner of the face's own triangles: the body's first
            // position need not lie on this face.
            Entity::Face(f) => mesh.and_then(|m| face_point(m, f)).map(|p| self.world(p)),
            Entity::Body => mesh
                .and_then(|m| m.positions.first())
                .map(|&p| self.world(p)),
        }
    }
}

/// A point of face `f`: a corner of its own triangles in `mesh`.
fn face_point(mesh: &BodyMesh, f: FaceId) -> Option<Point3> {
    let fm = mesh.faces.iter().find(|fm| fm.face == f)?;
    let corner = mesh.corners.get(fm.corners.start as usize)?;
    mesh.positions.get(corner.position as usize).copied()
}

/// A point of the surface: the middle of its domain, a finite end where
/// a direction is open one way, else 0.
fn surface_point(s: &Surface) -> Point3 {
    let mid = |[lo, hi]: [f64; 2]| match (lo.is_finite(), hi.is_finite()) {
        (true, true) => 0.5 * (lo + hi),
        (true, false) => lo,
        (false, true) => hi,
        (false, false) => 0.0,
    };
    let [u, v] = s.domain();
    s.point(mid(u), mid(v))
}

fn barycentric(p: Point3, t: &[Point3; 3]) -> [f64; 3] {
    let (v0, v1, v2) = (t[1] - t[0], t[2] - t[0], p - t[0]);
    let (d00, d01, d11) = (v0.dot(v0), v0.dot(v1), v1.dot(v1));
    let (d20, d21) = (v2.dot(v0), v2.dot(v1));
    let den = d00 * d11 - d01 * d01;
    if den == 0.0 || !den.is_finite() {
        return [1.0, 0.0, 0.0];
    }
    let v = (d11 * d20 - d01 * d21) / den;
    let w = (d00 * d21 - d01 * d20) / den;
    [1.0 - v - w, v, w]
}

/// Newton's method on `|C(t) - q|²` from `t`, kept inside `range`.
fn newton_curve(c: &Curve, q: Point3, mut t: f64, [lo, hi]: [f64; 2]) -> f64 {
    for _ in 0..32 {
        let e = c.eval(t);
        let r = e.point - q;
        let g = r.dot(e.d1);
        let mut h = e.d1.dot(e.d1) + r.dot(e.d2);
        if h <= 0.0 {
            h = e.d1.dot(e.d1);
        }
        if h <= 0.0 {
            break;
        }
        let next = (t - g / h).clamp(lo, hi);
        let done = (next - t).abs() <= 1e-15 * (1.0 + t.abs());
        t = next;
        if done {
            break;
        }
    }
    t
}

/// Newton's method on `|S(u, v) - q|²` from `uv`, kept inside the
/// surface's bounded directions; `None` where it doesn't settle.
fn newton_surface(s: &Surface, q: Point3, mut uv: Point2) -> Option<Point2> {
    let [[u0, u1], [v0, v1]] = s.domain();
    for _ in 0..32 {
        let e = s.eval(uv.x, uv.y);
        let r = e.point - q;
        let (gu, gv) = (r.dot(e.du), r.dot(e.dv));
        let (mut a, mut bb, mut c) = (
            e.du.dot(e.du) + r.dot(e.duu),
            e.du.dot(e.dv) + r.dot(e.duv),
            e.dv.dot(e.dv) + r.dot(e.dvv),
        );
        if a <= 0.0 || a * c - bb * bb <= 0.0 {
            (a, bb, c) = (e.du.dot(e.du), e.du.dot(e.dv), e.dv.dot(e.dv));
        }
        let det = a * c - bb * bb;
        if det <= 0.0 || !det.is_finite() {
            return None;
        }
        let du = (c * gu - bb * gv) / det;
        let dv = (a * gv - bb * gu) / det;
        let next = Point2::new((uv.x - du).clamp(u0, u1), (uv.y - dv).clamp(v0, v1));
        let done = (next - uv).length() <= 1e-15 * (1.0 + uv.to_vector().length());
        uv = next;
        if done {
            break;
        }
    }
    uv.x.is_finite().then_some(uv)
}

/// The minimum distance between `a`'s entity and `b`'s, each placed by
/// its `Rigid`. See the module documentation.
pub fn distance(
    a: (&Body, Entity, &Rigid),
    b: (&Body, Entity, &Rigid),
    opts: &DistanceOptions,
) -> Result<Distance, Error> {
    distance_with(a, b, opts, &Work::unlimited())
}

/// [`distance`] under `work`: `Cancelled` or `BudgetExceeded` when it
/// stops.
pub fn distance_with(
    a: (&Body, Entity, &Rigid),
    b: (&Body, Entity, &Rigid),
    opts: &DistanceOptions,
    work: &Work,
) -> Result<Distance, Error> {
    crate::work::run(work, |m| distance_in(a, b, opts, m))
}

/// [`distance`] with a meter.
pub(super) fn distance_in(
    a: (&Body, Entity, &Rigid),
    b: (&Body, Entity, &Rigid),
    opts: &DistanceOptions,
    meter: &Meter,
) -> Result<Distance, Error> {
    let (a, b) = (Side::new(a)?, Side::new(b)?);
    if let Some(d) = closed_form(&a, &b) {
        return Ok(d);
    }
    if opts.closed_only {
        return Err(MeasureError::Unsupported.into());
    }
    let loose = size_of(&a.bbox().union(&b.bbox()));
    sized(loose, |size, shrink| {
        nearest_at(&a, &b, opts, [size, loose], shrink, meter)
    })
}

/// The diagonal of a box, never below the resolution.
pub(super) fn size_of(b: &Box3) -> f64 {
    (b.max() - b.min()).length().max(LINEAR_RESOLUTION)
}

/// What a measure sized by some length found: its answer, or that the
/// entities' own meshes are less than half that long, and how long.
#[derive(Clone, Copy, Debug)]
pub(super) enum Sized<T> {
    Done(T),
    Smaller(f64),
}

/// The size of the measured entities, from their own meshes at `chord`,
/// where it is less than half of `size` (#2427). A face's box holds its
/// arcs' whole circles, so a gently bent panel's is many times the panel;
/// its mesh's box, grown by the chord and the tolerances, holds it closely.
/// A size only chooses chords and targets: every bound holds at any.
pub(super) fn smaller(
    sides: &[(&Side<'_>, Option<&BodyMesh>)],
    chord: f64,
    size: f64,
) -> Option<f64> {
    let all = sides
        .iter()
        .map(|(s, m)| Some(s.mesh_box(*m)?.grow(chord + s.tolerance())))
        .reduce(|x, y| Some(x?.union(&y?)))??;
    let own = size_of(&all);
    (own < 0.5 * size).then_some(own)
}

/// A measure `at` a size: `loose`, the faces' boxes', then the entities'
/// own while their meshes say it is less than half ([`smaller`]). Where the
/// finer chords of such a size are refused (too many triangles, say), the
/// answer is the one at `loose`, as it was before #2427: `at`'s second
/// argument is then false, and it keeps the size it is given.
pub(super) fn sized<T>(
    loose: f64,
    mut at: impl FnMut(f64, bool) -> Result<Sized<T>, Error>,
) -> Result<T, Error> {
    let mut size = loose;
    loop {
        match at(size, true) {
            Ok(Sized::Done(d)) => return Ok(d),
            // Less than half the last, and never below the resolution.
            Ok(Sized::Smaller(own)) => size = own,
            Err(e) if e == Error::Cancelled || size == loose => return Err(e),
            Err(_) => break,
        }
    }
    match at(loose, false)? {
        Sized::Done(d) => Ok(d),
        Sized::Smaller(_) => Err(MeasureError::Unsupported.into()),
    }
}

/// [`distance_in`]'s mesh rounds, its chords and target from `size`.
/// `loose`, never less, scales the rounding allowed for: the coordinates of
/// a small part of a large circle are the circle's.
fn nearest_at(
    a: &Side<'_>,
    b: &Side<'_>,
    opts: &DistanceOptions,
    [size, loose]: [f64; 2],
    shrink: bool,
    meter: &Meter,
) -> Result<Sized<Distance>, Error> {
    let target = opts.tolerance * size;
    let mut chord = (size * 1e-3)
        .max(target / 2.0)
        .max(10.0 * LINEAR_RESOLUTION);
    let mut last: Option<Distance> = None;
    for round in 0..ROUNDS {
        // A mesh round.
        meter.charge(1).map_err(|_| Error::Cancelled)?;
        let ma = mesh_of(a, chord, meter)?;
        let mb = mesh_of(b, chord, meter)?;
        if round == 0
            && let Some(d) = contained(a, b, ma.as_ref(), mb.as_ref(), meter)?
        {
            return Ok(Sized::Done(d));
        }
        let own = if round == 0 && shrink {
            smaller(&[(a, ma.as_ref()), (b, mb.as_ref())], chord, size)
        } else {
            None
        };
        let step = |clear_of, meets| {
            let at = Round {
                chord,
                size: loose,
                target,
                clear_of,
                meets,
            };
            let (pa, pb) = (
                Prep::of(a, ma.as_ref(), None),
                Prep::of(b, mb.as_ref(), None),
            );
            at.step(a, b, &pa, &pb, meter)
        };
        if let Some(own) = own {
            // Surely clear already, and nothing finer matters.
            if let Some(c) = opts.clear_of
                && let Step::Done(d) = step(Some(c), false)?
                && d.distance.value() - d.distance.bound() > c
            {
                return Ok(Sized::Done(d));
            }
            return Ok(Sized::Smaller(own));
        }
        match step(opts.clear_of, true)? {
            Step::Done(d) => return Ok(Sized::Done(d)),
            Step::Again(d) => last = Some(d),
        }
        let next = chord / 4.0;
        if next < 10.0 * LINEAR_RESOLUTION {
            break;
        }
        chord = next;
    }
    last.map(Sized::Done)
        .ok_or_else(|| MeasureError::Unsupported.into())
}

/// One mesh round of a measure: its chord, the size its rounding is
/// allowed for by, and its target.
#[derive(Clone, Copy, Debug)]
pub(super) struct Round {
    pub(super) chord: f64,
    pub(super) size: f64,
    pub(super) target: f64,
    pub(super) clear_of: Option<f64>,
    /// Whether a lower bound of zero is settled by [`meets`] this round.
    /// The thin pass leaves it to its last, finest round (#1498): at a
    /// coarse chord most near pairs' bounds reach zero, and each test
    /// intersects the faces exactly.
    pub(super) meets: bool,
}

/// One side's mesh pieces in a box tree, their hints by tag, and each
/// piece's own tolerance where it is measured locally
/// ([`Side::piece_slack`], the thin pass's, #1498); empty where the
/// entity's largest ([`Side::tolerance`]) is taken, as [`distance`] does.
pub(super) struct Prep {
    tree: Tree,
    hints: Vec<Hint>,
    slack: Vec<f64>,
}

impl Prep {
    /// `s`'s pieces of `mesh`, each with its own tolerance from `local`,
    /// the mesh's [`position_slack`], or the entity's for `None`.
    pub(super) fn of(s: &Side<'_>, mesh: Option<&BodyMesh>, local: Option<&[f64]>) -> Prep {
        let (pieces, hints) = s.pieces(mesh);
        let slack = match local {
            Some(at) => s.piece_slack(mesh, at, pieces.len()),
            None => Vec::new(),
        };
        Prep {
            tree: Tree::new(pieces),
            hints,
            slack,
        }
    }

    /// Whether some pair of pieces of `self` and `other` lies within `d`
    /// plus both pieces' own tolerances ([`Tree::any_within_less`]).
    pub(super) fn any_within(&self, other: &Prep, d: f64) -> bool {
        self.tree
            .any_within_less(&other.tree, d, &self.slack, &other.slack)
    }
}

/// Each position of `mesh`'s tolerance: a vertex's at a vertex, an edge's
/// at its inner samples, nothing inside a face (#1498).
pub(super) fn position_slack(body: &Body, mesh: &BodyMesh) -> Vec<f64> {
    let mut at = vec![0.0f64; mesh.positions.len()];
    for p in &mesh.edges {
        let edge = &body.edges[p.edge];
        let n = p.positions.len();
        for (k, &i) in p.positions.iter().enumerate() {
            let t = if k == 0 {
                body.vertices[edge.start].tolerance.get()
            } else if k + 1 == n {
                body.vertices[edge.end].tolerance.get()
            } else {
                edge.tolerance.get()
            };
            at[i as usize] = at[i as usize].max(t);
        }
    }
    at
}

/// What a round found: the measure, done, or its bound so far, wider
/// than the target.
#[derive(Clone, Copy, Debug)]
pub(super) enum Step {
    Done(Distance),
    Again(Distance),
}

impl Round {
    /// The round over `pa` and `pb`, `a`'s and `b`'s pieces of meshes at
    /// `self.chord`.
    pub(super) fn step(
        &self,
        a: &Side<'_>,
        b: &Side<'_>,
        pa: &Prep,
        pb: &Prep,
        meter: &Meter,
    ) -> Result<Step, Error> {
        let (chord, size) = (self.chord, self.size);
        let (ha, hb) = (&pa.hints, &pb.hints);
        // The tree walk, by the pieces it is built over.
        meter
            .charge((pa.tree.len() + pb.tree.len()) as u64)
            .map_err(|_| Error::Cancelled)?;
        let slack = |s: &Side<'_>| {
            if matches!(s.entity, Entity::Vertex(_)) {
                0.0
            } else {
                chord
            }
        };
        let (slack_a, slack_b) = (slack(a), slack(b));
        let near = pa.tree.nearest(&pb.tree).ok_or(MeasureError::Unsupported)?;
        let lower = if pa.slack.is_empty() || pb.slack.is_empty() {
            near.distance - slack_a - slack_b - a.tolerance() - b.tolerance() - 1e-12 * size
        } else {
            let least = pa
                .tree
                .nearest_less(&pb.tree, &pa.slack, &pb.slack, &near)
                .ok_or(MeasureError::Unsupported)?;
            least - slack_a - slack_b - 1e-12 * size
        };
        let (mut xa, mut at_a) = a.lift(near.a.0, ha[near.a.1 as usize]);
        let (mut xb, mut at_b) = b.lift(near.b.0, hb[near.b.1 as usize]);
        let mut upper = xa.distance(xb);
        // Surely clear of `clear_of` already: no finer round can matter
        // to [`super::thin`].
        if let Some(c) = self.clear_of
            && lower > c
        {
            return Ok(Step::Done(Distance {
                distance: Value::Bounded {
                    value: upper,
                    bound: upper - lower,
                },
                points: [xa, xb],
            }));
        }
        for _ in 0..40 {
            // A pair of Newton projections.
            meter.charge(1).map_err(|_| Error::Cancelled)?;
            let mut moved = false;
            if let Some((p, at)) = b.nearer(xa, at_b)
                && p.distance(xa) < upper
            {
                (xb, at_b, upper, moved) = (p, at, p.distance(xa), true);
            }
            if let Some((p, at)) = a.nearer(xb, at_a)
                && p.distance(xb) < upper
            {
                let d = p.distance(xb);
                moved |= upper - d > 1e-15 * size;
                (xa, at_a, upper) = (p, at, d);
            }
            if !moved {
                break;
            }
        }
        if lower <= 0.0 && !self.meets {
            return Ok(Step::Again(Distance {
                distance: Value::Bounded {
                    value: upper,
                    bound: upper,
                },
                points: [xa, xb],
            }));
        }
        let hit = if lower <= 0.0 {
            meets(a, b, upper, xa.lerp(xb, 0.5), meter)?
        } else {
            None
        };
        if let Some(p) = hit {
            return Ok(Step::Done(Distance {
                distance: Value::Exact(0.0),
                points: [p, p],
            }));
        }
        let d = Distance {
            distance: Value::Bounded {
                value: upper,
                bound: upper - lower.max(0.0),
            },
            points: [xa, xb],
        };
        Ok(if upper - lower.max(0.0) <= self.target {
            Step::Done(d)
        } else {
            Step::Again(d)
        })
    }
}

/// The entity meshed at `chord`, unless it is a vertex. A face is meshed
/// alone, its edges sampled from every face they bound (#2286): its
/// triangles are as close to it as the whole body's are, and the cost no
/// longer grows with the body. The whole body is meshed for a body, for an
/// edge, and for a face that doesn't mesh whole alone. A mesh that would
/// be too large or leaves the entity's faces out is refused, saying which.
pub(super) fn mesh_of(s: &Side<'_>, chord: f64, meter: &Meter) -> Result<Option<BodyMesh>, Error> {
    if matches!(s.entity, Entity::Vertex(_)) {
        return Ok(None);
    }
    let params = MeshParams {
        max_triangles: MAX_TRIANGLES,
        ..MeshParams::new(chord, 0.5)
    };
    if let Entity::Face(f) = s.entity
        && let Ok(m) = tessellate_faces_in(s.body, &[f], &params, meter)
        && m.faults.is_empty()
    {
        return Ok(Some(m));
    }
    let m = tessellate_in(s.body, &params, meter).map_err(super::unmeshed)?;
    let faces = s.faces();
    if let Some(f) = m
        .faults
        .iter()
        .find(|f| faces.contains(&f.face) || faces.is_empty())
    {
        return Err(super::face_unmeshed(s.body, f));
    }
    Ok(Some(m))
}

/// Zero where one side is a solid holding a point of the other.
fn contained(
    a: &Side<'_>,
    b: &Side<'_>,
    ma: Option<&BodyMesh>,
    mb: Option<&BodyMesh>,
    meter: &Meter,
) -> Result<Option<Distance>, Error> {
    for (solid, other, m) in [(a, b, mb), (b, a, ma)] {
        // A sheet has no inside to hold a point.
        if solid.entity != Entity::Body || solid.body.kind() != crate::topo::BodyKind::Solid {
            continue;
        }
        let Some(p) = other.some_point(m) else {
            continue;
        };
        match point_in_body_in(solid.body, solid.local(p), meter) {
            Ok(Inclusion::Inside | Inclusion::Boundary) => {
                return Ok(Some(Distance {
                    distance: Value::Exact(0.0),
                    points: [p, p],
                }));
            }
            Ok(Inclusion::Outside) => {}
            Err(_) => return Err(MeasureError::Uncertain.into()),
        }
    }
    Ok(None)
}

fn fail(f: Failure) -> Error {
    match f {
        Failure::Unsupported => MeasureError::Unsupported.into(),
        Failure::Uncertain => MeasureError::Uncertain.into(),
    }
}

/// Whether the entities meet, and a point where they do (placed as `a`
/// is). Vertices and pairs of edges meet where refinement brought them
/// within their tolerances (`upper`), at the refined pair's middle `mid`.
fn meets(
    a: &Side<'_>,
    b: &Side<'_>,
    upper: f64,
    mid: Point3,
    meter: &Meter,
) -> Result<Option<Point3>, Error> {
    let faces_a = a.faces();
    let faces_b = b.faces();
    let point_like = |s: &Side<'_>| matches!(s.entity, Entity::Vertex(_) | Entity::Edge(_));
    let vertex = |s: &Side<'_>| matches!(s.entity, Entity::Vertex(_));
    if (point_like(a) && point_like(b)) || vertex(a) || vertex(b) {
        let reach = a.tolerance() + b.tolerance() + LINEAR_RESOLUTION;
        return Ok((upper <= reach).then_some(mid));
    }
    // Bring b into a's frame.
    let rel = a.inverse.then_after(&b.place);
    let moved = b
        .body
        .transformed(&rel)
        .map_err(|_| MeasureError::Unsupported)?;
    let near_a = |f: FaceId| face_box(a.body, f);
    let bb = b.bbox().transform_rigid(&a.inverse);
    let grow = a.tolerance() + b.tolerance() + LINEAR_RESOLUTION;
    let edge_face =
        |body: &Body, e: EdgeId, other: &Body, f: FaceId| -> Result<Option<Point3>, Error> {
            let edge = &body.edges[e];
            let curve = &body.curves[edge.curve];
            let surface = &other.surfaces[other.faces[f].surface];
            let hits =
                curve_surface_in(curve, edge.interval, surface, grow, meter).map_err(fail)?;
            for h in hits {
                let p = match h {
                    CurveHit::Point { point, .. } => point,
                    CurveHit::On { t } => curve.point(0.5 * (t[0] + t[1])),
                };
                let (u, v) = surface.project(p).param;
                match point_in_face(other, f, Point2::new(u, v)).map_err(fail)? {
                    Place::Outside => {}
                    _ => return Ok(Some(p)),
                }
            }
            Ok(None)
        };
    match (a.entity, b.entity) {
        (Entity::Edge(e), _) => {
            for f in faces_b {
                if let Some(p) = edge_face(a.body, e, &moved, f)? {
                    return Ok(Some(a.world(p)));
                }
            }
            Ok(None)
        }
        (_, Entity::Edge(e)) => {
            for f in faces_a {
                if let Some(p) = edge_face(&moved, e, a.body, f)? {
                    return Ok(Some(a.world(p)));
                }
            }
            Ok(None)
        }
        _ => {
            for &fa in &faces_a {
                let box_a = near_a(fa).grow(grow);
                if !box_a.intersects(&bb.grow(grow)) {
                    continue;
                }
                for &fb in &faces_b {
                    if !box_a.intersects(&face_box(&moved, fb).grow(grow)) {
                        continue;
                    }
                    let meet = face_face_in((a.body, fa), (&moved, fb), meter).map_err(fail)?;
                    let p = match meet {
                        FaceMeet::Coincident { rims, whole, .. } => {
                            if whole {
                                // Neither face has a boundary, so every
                                // point of `fa`'s surface is on both.
                                Some(surface_point(&a.body.surfaces[a.body.faces[fa].surface]))
                            } else {
                                rims.first().map(|r| {
                                    let body = if r.of == 0 { a.body } else { &moved };
                                    let edge = &body.edges[r.edge];
                                    body.curves[edge.curve].point(0.5 * (r.range[0] + r.range[1]))
                                })
                            }
                        }
                        FaceMeet::Meet {
                            stretches,
                            contacts,
                            ..
                        } => stretches
                            .first()
                            .map(|s| s.curve.point(0.5 * (s.range[0] + s.range[1])))
                            .or(contacts.first().map(|c| c.point)),
                    };
                    if let Some(p) = p {
                        return Ok(Some(a.world(p)));
                    }
                }
            }
            Ok(None)
        }
    }
}

/// The exact distance where both entities are analytic and their
/// geometry's own distance is attained inside both.
pub(super) fn closed_form(a: &Side<'_>, b: &Side<'_>) -> Option<Distance> {
    use Entity::*;
    match (a.entity, b.entity) {
        (Vertex(v), Vertex(w)) => {
            let (p, q) = (
                a.world(a.body.vertices[v].point),
                b.world(b.body.vertices[w].point),
            );
            Some(exact(p, q))
        }
        (Vertex(v), Edge(_)) => {
            let p = a.world(a.body.vertices[v].point);
            point_edge(p, b).map(|q| exact(p, q))
        }
        (Edge(_), Vertex(_)) => closed_form(b, a).map(swap),
        (Vertex(v), Face(f)) => {
            let p = a.world(a.body.vertices[v].point);
            point_face(p, b, f).map(|q| exact(p, q))
        }
        (Face(_), Vertex(_)) => closed_form(b, a).map(swap),
        (Edge(e), Edge(g)) => lines(a, e, b, g),
        (Face(f), Face(g)) => planes(a, f, b, g),
        _ => None,
    }
}

fn exact(p: Point3, q: Point3) -> Distance {
    Distance {
        distance: Value::Exact(p.distance(q)),
        points: [p, q],
    }
}

fn swap(d: Distance) -> Distance {
    Distance {
        points: [d.points[1], d.points[0]],
        ..d
    }
}

/// The nearest point of a line or circle edge to `p`, where it lies
/// inside the edge: the curve's own projection is then the answer (a
/// circle's distance has one minimum round it).
fn point_edge(p: Point3, s: &Side<'_>) -> Option<Point3> {
    let Entity::Edge(e) = s.entity else {
        return None;
    };
    let edge = &s.body.edges[e];
    let c = &s.body.curves[edge.curve];
    let [t0, t1] = edge.interval;
    let q = s.local(p);
    let t = match c {
        Curve::Line(_) => c.project(q).param,
        Curve::Circle(_) => {
            let t = c.project(q).param;
            if c.distance(q) <= LINEAR_RESOLUTION {
                return None;
            }
            // Into the edge's period.
            let k = ((t0 - t) / core::f64::consts::TAU).ceil();
            t + k * core::f64::consts::TAU
        }
        _ => return None,
    };
    (t >= t0 && t <= t1).then(|| s.world(c.point(t)))
}

/// The nearest point of an analytic face to `p`, where the surface's own
/// nearest point lies inside the face.
fn point_face(p: Point3, s: &Side<'_>, f: FaceId) -> Option<Point3> {
    let surface = &s.body.surfaces[s.body.faces[f].surface];
    surface.frame()?;
    let q = s.local(p);
    let proj = surface.project(q);
    let (u, v) = proj.param;
    match point_in_face(s.body, f, Point2::new(u, v)) {
        Ok(Place::Inside | Place::OnEdge(_) | Place::OnVertex(_)) => Some(s.world(proj.point)),
        _ => None,
    }
}

/// Two straight edges: the nearest points of their lines where both lie
/// inside the edges.
fn lines(a: &Side<'_>, e: EdgeId, b: &Side<'_>, g: EdgeId) -> Option<Distance> {
    let ends = |s: &Side<'_>, e: EdgeId| {
        let edge = &s.body.edges[e];
        match &s.body.curves[edge.curve] {
            Curve::Line(l) => Some((
                s.world(l.origin()),
                s.place.apply_unit(l.dir()).get(),
                edge.interval,
            )),
            _ => None,
        }
    };
    let ((o1, d1, [s0, s1]), (o2, d2, [t0, t1])) = (ends(a, e)?, ends(b, g)?);
    let w = o1 - o2;
    let bdot = d1.dot(d2);
    let den = 1.0 - bdot * bdot;
    if den <= ANGULAR_RESOLUTION {
        return None;
    }
    let (dd, ee) = (d1.dot(w), d2.dot(w));
    let s = (bdot * ee - dd) / den;
    let t = (ee - bdot * dd) / den;
    (s >= s0 && s <= s1 && t >= t0 && t <= t1).then(|| exact(o1 + d1 * s, o2 + d2 * t))
}

/// Two planar faces facing each other on parallel planes: their planes'
/// separation, where a vertex of one projects inside the other.
fn planes(a: &Side<'_>, f: FaceId, b: &Side<'_>, g: FaceId) -> Option<Distance> {
    let plane = |s: &Side<'_>, f: FaceId| match &s.body.surfaces[s.body.faces[f].surface] {
        Surface::Plane(p) => Some((
            s.world(p.frame().origin()),
            s.place.apply_unit(p.frame().z()),
        )),
        _ => None,
    };
    let ((_, na), (_, nb)) = (plane(a, f)?, plane(b, g)?);
    if na.get().cross(nb.get()).length() > ANGULAR_RESOLUTION {
        return None;
    }
    for (from, ff, to, gg, flip) in [(a, f, b, g, false), (b, g, a, f, true)] {
        let mut vs: Vec<VertexId> = Vec::new();
        for l in from.body.face_loops(ff) {
            for fin in from.body.loop_fins(l) {
                if let Some(v) = from.body.fin_start(fin) {
                    vs.push(v);
                }
            }
        }
        vs.sort_unstable();
        for v in vs {
            let p = from.world(from.body.vertices[v].point);
            if let Some(q) = point_face(p, to, gg) {
                let d = exact(p, q);
                return Some(if flip { swap(d) } else { d });
            }
        }
    }
    None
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

    fn block() -> Body {
        primitive::block(OpKey(1), 1.0, 1.0, 1.0, &Rigid::IDENTITY)
            .unwrap()
            .0
    }

    fn ball(r: f64) -> Body {
        primitive::sphere(OpKey(2), r, &Rigid::IDENTITY).unwrap().0
    }

    fn opts() -> DistanceOptions {
        DistanceOptions::default()
    }

    /// A block `n` bores long, each 6 mm across and 10 mm from the next,
    /// the first's axis 4 mm from the block's near side.
    fn bored(n: usize) -> Body {
        use crate::boolean::{BooleanOp, Tool, ToolKey, boolean};
        let long = 0.01 * n as f64 + 0.002;
        let target = primitive::block(OpKey(1), long, 0.02, 0.01, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let tool = primitive::cylinder(OpKey(2), 0.003, 0.02, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let tools: Vec<Tool> = (0..n)
            .map(|i| Tool {
                key: ToolKey(i as u128 + 1),
                body: &tool,
                place: at(0.004 + 0.01 * i as f64, 0.01, -0.005),
            })
            .collect();
        boolean(OpKey(3), BooleanOp::Subtract, &target, &tools)
            .unwrap()
            .0
    }

    fn curved(b: &Body) -> Vec<FaceId> {
        b.faces()
            .filter(|&f| matches!(b.surfaces[b.faces[f].surface], Surface::Cylinder(_)))
            .collect()
    }

    /// The planar face whose box is flat at `x`.
    fn side_at(b: &Body, x: f64) -> FaceId {
        b.faces()
            .find(|&f| {
                let q = face_box(b, f);
                (q.min().x - x).abs() < 1e-6 && (q.max().x - x).abs() < 1e-6
            })
            .expect("a side")
    }

    /// Every pair of `b`'s faces measured with each face meshed alone,
    /// against a round over the whole body's mesh: the certified ranges
    /// meet and the values agree, and faces that share a vertex are 0
    /// apart. (Closed forms mesh nothing.)
    fn alone_as_whole(b: &Body) {
        let id = Rigid::IDENTITY;
        let faces: Vec<FaceId> = b.faces().collect();
        // unmetered: a test compares two answers, whatever they cost.
        let meter = Meter::free();
        let corners = |f: FaceId| -> std::collections::BTreeSet<VertexId> {
            b.face_loops(f)
                .flat_map(|l| b.loop_fins(l).map(|fin| b.fins[fin].edge))
                .flat_map(|e| [b.edges[e].start, b.edges[e].end])
                .collect()
        };
        for (i, &f) in faces.iter().enumerate() {
            for &g in &faces[i + 1..] {
                let got = distance(
                    (b, Entity::Face(f), &id),
                    (b, Entity::Face(g), &id),
                    &opts(),
                )
                .unwrap()
                .distance;
                if !corners(f).is_disjoint(&corners(g)) {
                    assert_eq!(got.value(), 0.0, "{f:?} {g:?} share a vertex");
                    continue;
                }
                let (x, y) = (
                    Side::new((b, Entity::Face(f), &id)).unwrap(),
                    Side::new((b, Entity::Face(g), &id)).unwrap(),
                );
                if closed_form(&x, &y).is_some() {
                    continue;
                }
                let all = x.bbox().union(&y.bbox());
                let size = (all.max() - all.min()).length();
                let chord = 1e-3 * size / 16.0;
                let params = MeshParams {
                    max_triangles: MAX_TRIANGLES,
                    ..MeshParams::new(chord, 0.5)
                };
                let whole = tessellate_in(b, &params, &meter).unwrap();
                assert!(whole.faults.is_empty());
                let round = Round {
                    chord,
                    size,
                    target: 0.0,
                    clear_of: None,
                    meets: true,
                };
                let (px, py) = (
                    Prep::of(&x, Some(&whole), None),
                    Prep::of(&y, Some(&whole), None),
                );
                let (Step::Done(d) | Step::Again(d)) =
                    round.step(&x, &y, &px, &py, &meter).unwrap();
                let want = d.distance;
                assert!(
                    got.value() - got.bound() <= want.value() + 1e-12
                        && want.value() - want.bound() <= got.value() + 1e-12,
                    "{f:?} {g:?}: {got:?} alone, {want:?} whole"
                );
                assert!(
                    (got.value() - want.value()).abs() <= 1e-9,
                    "{f:?} {g:?}: {got:?} alone, {want:?} whole"
                );
            }
        }
    }

    /// Trimmed faces, faces sharing an edge, and nearest points on edges:
    /// a bore's wall to a side it stops short of, two bores (#2286).
    #[test]
    fn a_face_meshed_alone_measures_as_in_its_body() {
        alone_as_whole(&bored(2));
    }

    /// The same where every edge and vertex is off its faces by 10 µm.
    #[test]
    fn a_face_with_tolerant_edges_measures_as_in_its_body() {
        use crate::heal::{HealOptions, heal, seamed};
        let by = Vector3::new(1e-5, 0.0, 0.0);
        let mut s = seamed(&bored(1), 1e-7).unwrap();
        for e in 0..s.edges.len() {
            let moved = s.curves[s.edges[e].curve].transformed(&Rigid::translation(by));
            s.curves.push(moved);
            s.edges[e].curve = s.curves.len() - 1;
        }
        for v in &mut s.vertices {
            v.point += by * 0.5;
        }
        let options = HealOptions {
            tighten: false,
            ..HealOptions::default()
        };
        let b = heal(OpKey(9), &s, &options).unwrap().0;
        assert!(b.edges().any(|e| b.edges[e].tolerance.get() >= 1e-5));
        alone_as_whole(&b);
    }

    /// Two faces' distance costs the same however many others their body
    /// has (#2286): it meshed all of them, every round.
    #[test]
    fn a_face_pairs_distance_doesnt_pay_for_the_rest_of_its_body() {
        let id = Rigid::IDENTITY;
        let units = |n: usize| {
            let b = bored(n);
            let near = |f: &FaceId| face_box(&b, *f).min().x < 0.002;
            let wall = curved(&b).into_iter().find(near).unwrap();
            let work = Work::unlimited();
            let d = distance_with(
                (&b, Entity::Face(wall), &id),
                (&b, Entity::Face(side_at(&b, 0.0)), &id),
                &opts(),
                &work,
            )
            .unwrap();
            assert!((d.distance.value() - 0.001).abs() < 1e-9, "{d:?}");
            work.spent()
        };
        let (two, twelve) = (units(2), units(12));
        assert!(twelve <= two + two / 2, "{two} units, then {twelve}");
    }

    /// `clear_of` ends a measure once its lower bound is beyond it, and
    /// changes nothing where it isn't: under the distance, and at it
    /// exactly (#2286).
    #[test]
    fn clear_of_ends_only_a_measure_surely_beyond_it() {
        let id = Rigid::IDENTITY;
        let b = bored(1);
        let wall = curved(&b)[0];
        let side = side_at(&b, 0.0);
        let run = |clear_of| {
            let work = Work::unlimited();
            let o = DistanceOptions { clear_of, ..opts() };
            let d = distance_with(
                (&b, Entity::Face(wall), &id),
                (&b, Entity::Face(side), &id),
                &o,
                &work,
            )
            .unwrap();
            (d, work.spent())
        };
        let (full, cost) = run(None);
        let v = full.distance;
        assert!((v.value() - 0.001).abs() < 1e-9, "{v:?}");
        // Its lower bound never passes these: refined as ever.
        for c in [0.001, v.value(), 0.0011, 0.01] {
            assert_eq!(run(Some(c)), (full, cost), "clear of {c}");
        }
        // Well short of it: one round settles it, and the bound still holds.
        let (d, less) = run(Some(0.0005));
        assert!(less < cost, "{less} units against {cost}");
        assert!(d.distance.value() - d.distance.bound() > 0.0005, "{d:?}");
        assert!(d.distance.holds(0.001, 1e-12), "{d:?}");
    }

    #[test]
    fn vertices_and_a_ball_are_exact() {
        let b = block();
        let s = ball(0.5);
        let v = b.vertices().next().unwrap();
        let p = b.vertices[v].point;
        let face = s.faces().next().unwrap();
        let place = at(p.x + 3.0, p.y + 4.0, p.z);
        let d = distance(
            (&b, Entity::Vertex(v), &Rigid::IDENTITY),
            (&s, Entity::Face(face), &place),
            &opts(),
        )
        .unwrap();
        assert_eq!(d.distance, Value::Exact(4.5));
        let d = distance(
            (&b, Entity::Vertex(v), &Rigid::IDENTITY),
            (&b, Entity::Vertex(v), &at(0.0, 0.0, 2.0)),
            &opts(),
        )
        .unwrap();
        assert_eq!(d.distance, Value::Exact(2.0));
    }

    #[test]
    fn facing_planes_are_exact_and_bodies_bounded() {
        let b = block();
        let place = at(1.25, 0.5, 0.0);
        let pick = |x: f64| {
            b.faces()
                .find(|&f| {
                    let Surface::Plane(p) = &b.surfaces[b.faces[f].surface] else {
                        return false;
                    };
                    (p.frame().origin().x - x).abs() < 1e-12 && p.frame().z().get().x.abs() > 0.999
                })
                .unwrap()
        };
        let d = distance(
            (&b, Entity::Face(pick(1.0)), &Rigid::IDENTITY),
            (&b, Entity::Face(pick(0.0)), &place),
            &opts(),
        )
        .unwrap();
        assert_eq!(d.distance, Value::Exact(0.25));
        let d = distance(
            (&b, Entity::Body, &Rigid::IDENTITY),
            (&b, Entity::Body, &place),
            &opts(),
        )
        .unwrap();
        assert!(d.distance.holds(0.25, 0.0), "{d:?}");
        assert!((d.distance.value() - 0.25).abs() < 1e-12, "{d:?}");
    }

    #[test]
    fn two_balls_converge_on_the_gap() {
        let s = ball(0.5);
        let d = distance(
            (&s, Entity::Body, &Rigid::IDENTITY),
            (&s, Entity::Body, &at(1.2, 0.9, 0.0)),
            &opts(),
        )
        .unwrap();
        let want = 1.5 - 1.0;
        assert!(d.distance.holds(want, 1e-12), "{d:?}");
        assert!((d.distance.value() - want).abs() < 1e-9, "{d:?}");
        assert!(d.distance.bound() <= 1e-4 * 3.0, "{d:?}");
        assert!((d.points[0].distance(Point3::ORIGIN) - 0.5).abs() < 1e-9);
    }

    #[test]
    fn overlapping_touching_and_held_bodies_are_zero() {
        let b = block();
        let zero = |place: Rigid, ea: Entity, eb: Entity| {
            distance((&b, ea, &Rigid::IDENTITY), (&b, eb, &place), &opts())
                .unwrap()
                .distance
        };
        assert_eq!(
            zero(at(0.5, 0.5, 0.5), Entity::Body, Entity::Body),
            Value::Exact(0.0)
        );
        assert_eq!(
            zero(at(1.0, 0.2, 0.3), Entity::Body, Entity::Body),
            Value::Exact(0.0)
        );
        let small = primitive::block(OpKey(3), 0.2, 0.2, 0.2, &at(0.4, 0.4, 0.4))
            .unwrap()
            .0;
        let d = distance(
            (&b, Entity::Body, &Rigid::IDENTITY),
            (&small, Entity::Body, &Rigid::IDENTITY),
            &opts(),
        )
        .unwrap();
        assert_eq!(d.distance, Value::Exact(0.0));
        // Two faces of one box share an edge.
        let mut faces = b.faces();
        let (f, g) = (faces.next().unwrap(), faces.next().unwrap());
        let shared = b.face_loops(f).any(|l| {
            b.loop_fins(l).any(|x| {
                b.edge_fins(b.fins[x].edge)
                    .any(|y| b.loops[b.fins[y].loop_].face == g)
            })
        });
        if shared {
            assert_eq!(
                zero(Rigid::IDENTITY, Entity::Face(f), Entity::Face(g)),
                Value::Exact(0.0)
            );
        }
    }

    #[test]
    fn the_same_bits_on_one_thread_and_many() {
        let s = ball(0.5);
        let b = block();
        let run = || {
            distance(
                (&s, Entity::Body, &Rigid::IDENTITY),
                (&b, Entity::Body, &at(0.7, -0.2, 0.1)),
                &opts(),
            )
            .unwrap()
        };
        let one = rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .build()
            .unwrap()
            .install(run);
        let four = rayon::ThreadPoolBuilder::new()
            .num_threads(4)
            .build()
            .unwrap()
            .install(run);
        assert_eq!(one, four);
        assert!(one.distance.holds(0.5f64.sqrt() - 0.5, 1e-12), "{one:?}");
    }

    #[test]
    fn dead_entities_are_refused() {
        let b = block();
        let mut c = b.clone();
        let none = Body::new();
        assert_eq!(
            distance(
                (&none, Entity::Body, &Rigid::IDENTITY),
                (&c, Entity::Body, &Rigid::IDENTITY),
                &opts()
            ),
            Err(MeasureError::NotAnEntity.into())
        );
        c.compact();
    }

    /// #2427: a measure at the entities' own size that is refused falls
    /// back to the faces' boxes' size, and says that one's answer or
    /// refusal; a cancel ends it at once.
    #[test]
    fn a_smaller_size_refused_leaves_the_larger_ones_answer() {
        let big = Error::MeshTooLarge { triangles: 9 };
        let go = |fine: Error, loose: Result<Sized<u8>, Error>| {
            let mut calls = Vec::new();
            let r = sized(8.0, |size, shrink| {
                calls.push((size, shrink));
                match (size == 8.0, shrink) {
                    (true, true) => Ok(Sized::Smaller(3.0)),
                    (true, false) => loose.clone(),
                    _ => Err(fine.clone()),
                }
            });
            (r, calls)
        };
        let tried = vec![(8.0, true), (3.0, true), (8.0, false)];
        assert_eq!(go(big.clone(), Ok(Sized::Done(7))), (Ok(7), tried.clone()));
        let other = Error::Degenerate;
        assert_eq!(go(big, Err(other.clone())), (Err(other), tried.clone()));
        let (r, calls) = go(Error::Cancelled, Ok(Sized::Done(7)));
        assert_eq!((r, calls), (Err(Error::Cancelled), tried[..2].to_vec()));
    }

    /// A measure asked only whether its pair is clear of a length says so
    /// from its first meshes, as before #2427.
    #[test]
    fn a_pair_surely_clear_is_not_measured_again() {
        use crate::boolean::{BooleanOp, Tool, ToolKey, boolean};
        use crate::name::OpKey;
        let (block, _) = crate::primitive::block(
            OpKey(1),
            0.1,
            0.04,
            0.1,
            &Rigid::translation(crate::geom::Vector3::new(-0.05, 4.98, 0.0)),
        )
        .unwrap();
        let (round, _) = crate::primitive::cylinder(OpKey(2), 5.0, 0.1, &Rigid::IDENTITY).unwrap();
        let tools = [Tool {
            body: &round,
            place: Rigid::IDENTITY,
            key: ToolKey(1),
        }];
        let b = boolean(OpKey(9), BooleanOp::Intersect, &block, &tools)
            .unwrap()
            .0;
        let far = Rigid::translation(crate::geom::Vector3::new(0.0, 0.2, 0.0));
        let at = |clear_of| {
            let opts = DistanceOptions {
                clear_of,
                ..DistanceOptions::default()
            };
            let whole = (&b, Entity::Body, &Rigid::IDENTITY);
            distance(whole, (&b, Entity::Body, &far), &opts).unwrap()
        };
        let (quick, full) = (at(Some(0.05)).distance, at(None).distance);
        assert!(quick.value() - quick.bound() > 0.05, "{quick:?}");
        assert!(
            full.bound() < 1e-4 && full.bound() < quick.bound() / 10.0,
            "{full:?} {quick:?}"
        );
        assert!((full.value() - quick.value()).abs() <= quick.bound());
    }
}
