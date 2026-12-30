//! A body's narrow gaps (ryumfg 1.B): pairs of its faces that face each
//! other across less than a limit. The kernel's thin pass measures them.
//! It leaves some pairs open, and those that certainly can't face each
//! other are let go here: by a mesh whose triangles' normals are known
//! within a certified turn.

use crate::doc::id::Id;
use crate::error::{Code, Error, Result};
use crate::mfg::corners::Seen;
use crate::mfg::facts::{At, CHORD, TURN, array};
use rayon::prelude::*;
use ryukei::geom::{Point3, Rigid, Surface, Vector3};
use ryukei::intersect::face_box;
use ryukei::interval::Interval;
use ryukei::measure::{
    DistanceOptions, Entity, MeshTree, ThinKind, ThinOptions, Value, distance_with, thin_with,
};
use ryukei::mesh::{BodyMesh, FaceMesh};
use ryukei::tol::LINEAR_RESOLUTION;
use ryukei::topo::{Body, FaceId, Sense, VertexId};
use ryumfg::{Gap, Gaps, Unsure};
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::PI;

/// Two sides face each other when their outward normals are at least this
/// far apart, radians: 120 degrees, as the kernel's thin pass has it.
const FACING: f64 = 2.0 * std::f64::consts::FRAC_PI_3;

/// Two sides nearer to parallel than this don't close in on each other.
const PARALLEL: f64 = 1e-9;

/// How finely a gap is measured, metres.
const CLOSE: f64 = 1e-7;

/// How many of one slot's pairs are.
const FINE: usize = 8;

/// Two faces, how far apart they are at least and at most, and where.
#[derive(Clone, Copy, Debug)]
struct Close {
    faces: [FaceId; 2],
    points: [Point3; 2],
    lo: f64,
    hi: f64,
}

impl Close {
    fn of(faces: [FaceId; 2], d: Value, points: [Point3; 2]) -> Self {
        let (v, b) = (d.value(), d.bound());
        let (lo, hi) = (v - b, v + b);
        Self {
            faces,
            points,
            lo,
            hi,
        }
    }
}

/// A place on a face: a triangle's corners and their outward normals, and
/// how far the normal may turn from them over it. None when it may turn
/// any way.
struct Piece {
    points: [Point3; 3],
    normals: [Vector3; 3],
    turn: Option<f64>,
}

/// A face's mesh.
struct Side {
    /// In the order `nodes` ranges over them.
    pieces: Vec<Piece>,
    /// The first is the root; none for no pieces.
    nodes: Vec<Node>,
    /// How far the face may be from it.
    off: f64,
}

/// Some of a face's pieces: the box that holds them, and the cone that
/// holds their normals.
struct Node {
    lo: Point3,
    hi: Point3,
    axis: Vector3,
    /// The cone's half-angle; a half turn when they may point any way.
    half: f64,
    range: [usize; 2],
    kids: Option<[usize; 2]>,
}

/// How many pieces a node isn't split at.
const LEAF: usize = 4;

impl At<'_> {
    /// This solid's gaps narrower than `limit`, metres, where `seen` is
    /// what its holes and corners took.
    pub(super) fn gaps(&self, limit: f64, seen: &Seen, solid: &Id, out: &mut Gaps) -> Result<()> {
        let body = &self.b.body;
        // At the limit is clear, so what measures as the limit within the
        // resolution isn't asked for.
        let threshold = limit - LINEAR_RESOLUTION;
        let probe = std::time::Instant::now();
        let work = crate::work::work(self.job);
        let r = thin_with(body, &ThinOptions { threshold }, &work).map_err(|e| {
            crate::work::stopped(&e, self.job)
                .unwrap_or_else(|| Error::new(Code::Internal, format!("mfg check: {e}")))
        })?;
        eprintln!("PROBE thin {:?}: {} thin {} unchecked", probe.elapsed(), r.thin.len(), r.unchecked.len());
        let corners: BTreeMap<FaceId, BTreeSet<VertexId>> =
            body.faces().map(|f| (f, vertices(body, f))).collect();
        let touch = |a: FaceId, b: FaceId| a == b || !corners[&a].is_disjoint(&corners[&b]);
        // A hole's wall against another's is the hole rules'; against
        // anything else, a post in it say, it is a side like any other.
        let hole = |p: &[FaceId; 2]| p.iter().all(|f| seen.hole.contains(f));

        let (mut found, mut open): (Vec<Close>, Vec<[FaceId; 2]>) = (Vec::new(), Vec::new());
        let mut pass = |why| *out.passed.entry(why).or_default() += 1;
        let took = |f: &FaceId| seen.unsure.contains(f) || seen.hole.contains(f);
        let mut sort = |t: Close, found: &mut Vec<Close>| {
            if t.faces.iter().all(took) {
                pass("the sides of a wall that may be a hole's aren't taken for a slot's");
            } else if self.narrows(&t, &seen.round, &touch) {
                pass("where two walls close in on a rounded corner isn't taken for a slot");
            } else {
                found.push(t);
            }
        };
        for t in r.thin.iter().filter(|t| !hole(&t.faces)) {
            match t.kind {
                ThinKind::Wall => {}
                // Where it is nearest they don't face; elsewhere they may.
                ThinKind::Narrow => open.push(t.faces),
                ThinKind::Gap => sort(Close::of(t.faces, t.distance, t.points), &mut found),
            }
        }
        open.extend(r.unchecked.iter().chain(&r.skipped).filter(|p| !hole(p)));
        // A free-form face may close in on itself, which no pair shows.
        let alone = body.faces().filter(|f| {
            let surface = body.face(*f).and_then(|x| body.surface(x.surface));
            let plain = matches!(
                surface,
                Some(
                    Surface::Plane(_)
                        | Surface::Cylinder(_)
                        | Surface::Cone(_)
                        | Surface::Sphere(_)
                        | Surface::Torus(_)
                )
            );
            !plain && !took(f)
        });
        open.extend(alone.map(|f| [f, f]));
        let mut left = Vec::new();
        for (pair, at) in self.may_face(&open, threshold)? {
            // Measured as finely as it can be.
            let fine = match pair[0] == pair[1] {
                true => None,
                false => self.close(pair, threshold)?,
            };
            match fine {
                Some(t) if t.lo >= threshold => {}
                Some(t) if self.facing(&t) => sort(t, &mut found),
                _ => left.push((pair, at)),
            }
        }

        // Pairs whose sides touch are one slot, as its walls and the
        // rounding at their feet are.
        let same = |[p, q]: [FaceId; 2], [r, s]: [FaceId; 2]| {
            touch(p, r) && touch(q, s) || touch(p, s) && touch(q, r)
        };
        while let Some(first) = found.pop() {
            let mut slot = vec![first];
            let mut next = 0;
            while next < slot.len() {
                let on = slot[next].faces;
                let (with, rest): (Vec<Close>, _) =
                    found.into_iter().partition(|t| same(on, t.faces));
                slot.extend(with);
                found = rest;
                next += 1;
            }
            // The nearest are measured finely.
            for _ in 0..FINE {
                let least = slot
                    .iter_mut()
                    .min_by(|a, b| a.lo.total_cmp(&b.lo).then_with(|| a.faces.cmp(&b.faces)))
                    .expect("never empty");
                if least.hi - least.lo <= 2.0 * CLOSE {
                    break;
                }
                match self.close(least.faces, f64::INFINITY)? {
                    Some(t) if t.hi - t.lo < least.hi - least.lo => *least = t,
                    _ => break,
                }
            }
            let least = slot
                .iter()
                .min_by(|a, b| a.hi.total_cmp(&b.hi).then_with(|| a.faces.cmp(&b.faces)))
                .expect("never empty");
            let mut faces: BTreeSet<FaceId> = slot.iter().flat_map(|t| t.faces).collect();
            // One that couldn't be told, beside a slot that is too narrow
            // already, changes nothing.
            left.retain(|(pair, _)| {
                let beside = pair[0] != pair[1] && slot.iter().any(|t| same(t.faces, *pair));
                if beside {
                    faces.extend(pair);
                }
                !beside
            });
            let lo = slot.iter().map(|t| t.lo).fold(least.lo, f64::min);
            let [p, q] = least.points;
            out.gaps.push(Gap {
                features: self.whose(faces.iter().copied(), solid),
                members: self.faces_named(faces.iter().copied()),
                at: array(p + (q - p) * 0.5),
                width: Interval::point(lo.max(0.0)).hull(Interval::point(least.hi)),
            });
        }
        out.gaps.sort_by(|a, b| a.members.cmp(&b.members));
        for (pair, at) in left {
            let faces: BTreeSet<FaceId> = pair.into_iter().collect();
            let why = match faces.len() {
                1 => "how near a free-form face comes to itself isn't measured",
                _ => "how far apart two faces are can't be told",
            };
            out.unsure.push(Unsure {
                reason: why.into(),
                features: self.whose(faces.iter().copied(), solid),
                members: self.faces_named(faces.iter().copied()),
                at: Some(array(at)),
                whole: false,
            });
        }
        Ok(())
    }

    /// Two faces' distance as finely as it is measured, unless it is past
    /// `clear`.
    fn close(&self, faces: [FaceId; 2], clear: f64) -> Result<Option<Close>> {
        let body = &self.b.body;
        let size = {
            let [a, b] = faces.map(|f| face_box(body, f));
            let all = a.union(&b);
            (all.max() - all.min()).length().max(CLOSE)
        };
        let opts = DistanceOptions {
            tolerance: CLOSE / size,
            clear_of: clear.is_finite().then_some(clear),
            ..DistanceOptions::default()
        };
        let side = |f: FaceId| (body, Entity::Face(f), &Rigid::IDENTITY);
        let work = crate::work::work(self.job);
        match distance_with(side(faces[0]), side(faces[1]), &opts, &work) {
            Ok(d) => Ok(Some(Close::of(faces, d.distance, d.points))),
            Err(e) => match crate::work::stopped(&e, self.job) {
                Some(e) => Err(e),
                None => Ok(None),
            },
        }
    }

    /// Face `f`'s outward normal at its point nearest `p`.
    fn outward(&self, f: FaceId, p: Point3) -> Option<Vector3> {
        let body = &self.b.body;
        let face = body.face(f)?;
        let s = body.surface(face.surface)?;
        let (u, v) = s.project(p).param;
        let n = s.normal(u, v)?.get();
        Some(match face.sense {
            Sense::Forward => n,
            Sense::Reversed => -n,
        })
    }

    /// Whether `t`'s faces face each other where they are nearest.
    fn facing(&self, t: &Close) -> bool {
        let [p, q] = t.points;
        let (Some(m), Some(n)) = (self.outward(t.faces[0], p), self.outward(t.faces[1], q)) else {
            return false;
        };
        let d = q - p;
        m.dot(n) <= -0.5 && m.dot(d) > 0.0 && n.dot(d) < 0.0
    }

    /// Whether `t`'s sides are narrowest where one rounded corner joins
    /// them, and widen from there: a sharp angle, whose corner is judged by
    /// its radius. A slot's round end joins sides that run alongside each
    /// other.
    fn narrows(
        &self,
        t: &Close,
        round: &BTreeSet<FaceId>,
        touch: &impl Fn(FaceId, FaceId) -> bool,
    ) -> bool {
        let body = &self.b.body;
        let surface = |f: FaceId| body.face(f).and_then(|f| body.surface(f.surface));
        let [a, b] = t.faces;
        let (Some(m), Some(n)) = (self.outward(a, t.points[0]), self.outward(b, t.points[1]))
        else {
            return false;
        };
        if m.cross(n).length() <= PARALLEL {
            return false;
        }
        round.iter().any(|&f| {
            let on = |p: Point3| surface(f).is_some_and(|s| s.project(p).distance <= 1e-6);
            f != a && f != b && touch(f, a) && touch(f, b) && t.points.iter().all(|p| on(*p))
        })
    }

    /// Which of `pairs` may face each other within `reach`, each with a
    /// place it may be; the rest certainly don't anywhere.
    fn may_face(&self, pairs: &[[FaceId; 2]], reach: f64) -> Result<Vec<([FaceId; 2], Point3)>> {
        if pairs.is_empty() {
            return Ok(Vec::new());
        }
        let probe = std::time::Instant::now();
        let sides = self.sides(pairs)?;
        eprintln!("PROBE sides {} pairs {} pieces {:?}", pairs.len(), sides.values().map(|s| s.pieces.len()).sum::<usize>(), probe.elapsed());
        let found: Result<Vec<_>> = pairs
            .par_iter()
            .map(|&[a, b]| {
                self.job.check()?;
                let at = match (sides.get(&a), sides.get(&b)) {
                    (Some(p), Some(q)) => p.may_face(q, a == b, reach),
                    _ => Some(self.middle(&[a])),
                };
                Ok(at.map(|at| ([a, b], at)))
            })
            .collect();
        eprintln!("PROBE searched {:?}", probe.elapsed());
        Ok(found?.into_iter().flatten().collect())
    }

    /// The faces of `pairs` meshed, those that mesh.
    fn sides(&self, pairs: &[[FaceId; 2]]) -> Result<BTreeMap<FaceId, Side>> {
        let body = &self.b.body;
        let want: BTreeSet<FaceId> = pairs.iter().flatten().copied().collect();
        // The free-form ones are meshed already.
        let had = self.free.get();
        let rest: Vec<FaceId> = want
            .iter()
            .copied()
            .filter(|f| had.is_none_or(|m| m.faces.iter().all(|x| x.face != *f)))
            .collect();
        let own = match rest.is_empty() {
            true => None,
            false => self.meshed(&rest)?,
        };
        let side = |(mesh, f): (&BodyMesh, &FaceMesh)| {
            let face = body.face(f.face)?;
            let surface = body.surface(face.surface)?;
            // A mesh is off by the chord, and at an edge by its tolerance.
            let loose = body
                .face_loops(f.face)
                .flat_map(|l| body.loop_fins(l))
                .filter_map(|x| Some(body.edge(body.fin(x)?.edge)?.tolerance.get()))
                .fold(0.0, f64::max);
            let off = CHORD + 2.0 * loose + LINEAR_RESOLUTION;
            let range = f.triangles.start as usize..f.triangles.end as usize;
            let pieces: Vec<Piece> = mesh.triangles[range]
                .iter()
                .map(|t| {
                    let c = t.map(|i| mesh.corners[i as usize]);
                    let points = c.map(|c| mesh.positions[c.position as usize]);
                    let across = |of: fn(&ryukei::mesh::Corner) -> f64| {
                        let all = c.iter().map(of);
                        all.clone().fold(f64::NEG_INFINITY, f64::max)
                            - all.fold(f64::INFINITY, f64::min)
                    };
                    let (du, dv) = (across(|c| c.uv.x), across(|c| c.uv.y));
                    let turn = match surface {
                        _ if f.strip => None,
                        Surface::Plane(_) => Some(0.0),
                        Surface::Cylinder(_) | Surface::Cone(_) => Some(du),
                        Surface::Sphere(_) | Surface::Torus(_) => Some(du + dv),
                        // The mesh holds it to TURN, but for pieces about as
                        // small as the chord, across or along: a small
                        // fillet's are all like that.
                        _ if thinnest(&points) > 2.0 * off => Some(TURN),
                        s => {
                            let range = |of: fn(&ryukei::mesh::Corner) -> f64| {
                                let all = c.iter().map(of);
                                let lo = all.clone().fold(f64::INFINITY, f64::min);
                                [lo, all.fold(f64::NEG_INFINITY, f64::max)]
                            };
                            let b = s.derivative_bound([range(|c| c.uv.x), range(|c| c.uv.y)]);
                            let along = |rate: f64, d: f64| if d > 0.0 { rate * d } else { 0.0 };
                            let turn = along(b.turn_u, du) + along(b.turn_v, dv);
                            turn.is_finite().then_some(turn)
                        }
                    };
                    Piece {
                        points,
                        normals: c.map(|c| c.normal.get()),
                        turn,
                    }
                })
                .collect();
            Some((f.face, Side::new(pieces, off)))
        };
        let all: Vec<(&BodyMesh, &FaceMesh)> = had
            .into_iter()
            .chain(&own)
            .flat_map(|m| m.faces.iter().map(move |f| (m, f)))
            .filter(|(_, f)| want.contains(&f.face))
            .collect();
        Ok(all.into_par_iter().filter_map(side).collect())
    }
}

impl Side {
    fn new(mut pieces: Vec<Piece>, off: f64) -> Side {
        let mut nodes = Vec::new();
        if !pieces.is_empty() {
            let all = [0, pieces.len()];
            Node::split(&mut pieces, all, &mut nodes);
        }
        Side { pieces, nodes, off }
    }

    /// Somewhere on `self` that may face a place on `o` within `reach` of
    /// it, if there is one; `same` when `o` is `self`. Whole groups of
    /// pieces are let go at once where their cones or their boxes show that
    /// none of them can.
    fn may_face(&self, o: &Side, same: bool, reach: f64) -> Option<Point3> {
        if self.nodes.is_empty() || o.nodes.is_empty() {
            return None;
        }
        let off = self.off + o.off;
        let mut stack = vec![(0, 0)];
        while let Some((i, j)) = stack.pop() {
            let (a, b) = (&self.nodes[i], &o.nodes[j]);
            if !a.may_face(b, reach, off) {
                continue;
            }
            match (a.kids, b.kids) {
                (None, None) => {
                    for k in a.range[0]..a.range[1] {
                        for l in b.range[0]..b.range[1] {
                            let (x, y) = (&self.pieces[k], &o.pieces[l]);
                            if !(same && k == l) && x.may_face(y, off) && x.within(y, reach + off) {
                                return Some(x.points[0]);
                            }
                        }
                    }
                }
                // Each two of its own pieces once.
                (Some([p, q]), Some(_)) if same && i == j => {
                    stack.extend([(q, q), (p, q), (p, p)]);
                }
                (Some([p, q]), None) => stack.extend([(q, j), (p, j)]),
                (None, Some([p, q])) => stack.extend([(i, q), (i, p)]),
                (Some([p, q]), Some([r, s])) => {
                    stack.extend([(q, s), (q, r), (p, s), (p, r)]);
                }
            }
        }
        None
    }
}

impl Node {
    /// The node of `pieces[range]` and those under it, put in `out`: its
    /// place there.
    fn split(pieces: &mut [Piece], range: [usize; 2], out: &mut Vec<Node>) -> usize {
        let own = &mut pieces[range[0]..range[1]];
        let points = || own.iter().flat_map(|p| p.points);
        let lo = points().reduce(|a, b| Point3::new(a.x.min(b.x), a.y.min(b.y), a.z.min(b.z)));
        let hi = points().reduce(|a, b| Point3::new(a.x.max(b.x), a.y.max(b.y), a.z.max(b.z)));
        let (lo, hi) = (lo.expect("never empty"), hi.expect("never empty"));
        let at = out.len();
        out.push(Node {
            lo,
            hi,
            axis: Vector3::ZERO,
            half: PI,
            range,
            kids: None,
        });
        if own.len() <= LEAF {
            let (axis, half) = cone(own.iter().map(|p| {
                // Within its turn of each corner's normal.
                (p.normals[0], p.turn.unwrap_or(PI))
            }));
            (out[at].axis, out[at].half) = (axis, half);
            return at;
        }
        let d = hi - lo;
        let along = |p: &Piece| {
            let of = |p: Point3| match (d.x >= d.y && d.x >= d.z, d.y >= d.z) {
                (true, _) => p.x,
                (_, true) => p.y,
                _ => p.z,
            };
            p.points.map(of).iter().sum::<f64>()
        };
        own.sort_by(|a, b| along(a).total_cmp(&along(b)));
        let mid = range[0] + own.len() / 2;
        let p = Node::split(pieces, [range[0], mid], out);
        let q = Node::split(pieces, [mid, range[1]], out);
        let (axis, half) = cone([p, q].iter().map(|k| (out[*k].axis, out[*k].half)));
        out[at].axis = axis;
        out[at].half = half;
        out[at].kids = Some([p, q]);
        at
    }

    /// Whether a piece of `self` and one of `o` may face each other within
    /// `reach`, both surfaces within `off` of their triangles.
    fn may_face(&self, o: &Node, reach: f64, off: f64) -> bool {
        let gap = |a: f64, b: f64, c: f64, d: f64| (c - b).max(a - d).max(0.0);
        let apart = Vector3::new(
            gap(self.lo.x, self.hi.x, o.lo.x, o.hi.x),
            gap(self.lo.y, self.hi.y, o.lo.y, o.hi.y),
            gap(self.lo.z, self.hi.z, o.lo.z, o.hi.z),
        );
        if apart.length() > (reach + off) * (1.0 + SLACK) {
            return false;
        }
        let most = angle(self.axis, o.axis) + self.half + o.half;
        most >= FACING - SLACK && self.looks_at(o, off) && o.looks_at(self, off)
    }

    /// Whether some point of `o` may be in front of a piece of `self`.
    fn looks_at(&self, o: &Node, off: f64) -> bool {
        let (near, far) = (o.lo - self.hi, o.hi - self.lo);
        let most = |n: f64, a: f64, b: f64| (n * a).max(n * b);
        let along = most(self.axis.x, near.x, far.x)
            + most(self.axis.y, near.y, far.y)
            + most(self.axis.z, near.z, far.z);
        let long = Vector3::new(
            near.x.abs().max(far.x.abs()),
            near.y.abs().max(far.y.abs()),
            near.z.abs().max(far.z.abs()),
        );
        // A normal's end is no farther from the axis's than its angle.
        along + self.half * (long.length() + off) + off >= 0.0
    }
}

/// Rounding's share of the tests on boxes and cones.
const SLACK: f64 = 1e-9;

/// A cone that holds `all`, each an axis and a half-angle.
fn cone(all: impl Iterator<Item = (Vector3, f64)> + Clone) -> (Vector3, f64) {
    let sum = all.clone().fold(Vector3::ZERO, |s, (a, _)| s + a);
    let Some(axis) = sum.normalize().map(|a| a.get()) else {
        return (Vector3::ZERO, PI);
    };
    let half = all.map(|(a, h)| angle(axis, a) + h).fold(0.0, f64::max);
    (axis, (half + SLACK).min(PI))
}

/// The angle between two directions; none for no direction, whose cone
/// holds every one.
fn angle(m: Vector3, n: Vector3) -> f64 {
    ryukei::math::atan2(m.cross(n).length(), m.dot(n))
}

impl Piece {
    /// Whether somewhere on `self` and `o` a normal may point across open
    /// space at the other's, where either surface is within `off` of its
    /// triangle, both together.
    fn may_face(&self, o: &Piece, off: f64) -> bool {
        let (Some(a), Some(b)) = (self.turn, o.turn) else {
            return true;
        };
        // Each normal is within its turn of every corner's.
        let opposed = |m: &Vector3| {
            o.normals
                .iter()
                .all(|n| angle(*m, *n) + a + b >= FACING - SLACK)
        };
        if !self.normals.iter().all(opposed) {
            return false;
        }
        // The other has to be out in front of it: of all its corners, and
        // so of all its points.
        self.looks_at(o, a, off) && o.looks_at(self, b, off)
    }

    /// Whether its triangle and `o`'s are within `d` of each other.
    fn within(&self, o: &Piece, d: f64) -> bool {
        let one = |p: &Piece| MeshTree::new(vec![p.points]);
        one(self).any_within(&one(o), d)
    }

    /// Whether some point of `o` may be in front of `self`, whose normal
    /// turns by `turn`.
    fn looks_at(&self, o: &Piece, turn: f64, off: f64) -> bool {
        let (sin, _) = ryukei::math::sin_cos(turn.min(std::f64::consts::FRAC_PI_2));
        let front = |n: &Vector3| {
            let all = self
                .points
                .iter()
                .flat_map(|p| o.points.iter().map(move |q| *q - *p));
            all.fold(f64::NEG_INFINITY, |m, d| {
                // The normal's turn tips it by no more than the distance's
                // share of it.
                m.max(d.dot(*n) + 2.0 * sin * (d.length() + off))
            })
        };
        self.normals.iter().all(|n| front(n) + off > 0.0)
    }
}

/// A triangle's least height.
fn thinnest(t: &[Point3; 3]) -> f64 {
    let [a, b, c] = *t;
    let most = (b - a).length().max((c - b).length()).max((a - c).length());
    if most == 0.0 {
        return 0.0;
    }
    (b - a).cross(c - a).length() / most
}

/// A face's vertices.
fn vertices(body: &Body, f: FaceId) -> BTreeSet<VertexId> {
    body.face_loops(f)
        .flat_map(|l| body.loop_fins(l))
        .filter_map(|x| body.edge(body.fin(x)?.edge))
        .flat_map(|e| [e.start, e.end])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Small triangles about `at`, over a box `wide` across, their normals
    /// about `way`, each turned by up to `lean`.
    fn side(seed: &mut u64, at: Point3, wide: f64, way: Vector3, lean: f64) -> Side {
        let mut next = || {
            *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (*seed >> 33) as f64 / (1u64 << 31) as f64 - 0.5
        };
        let pieces = (0..60)
            .map(|k| {
                let mut v = |w: f64| Vector3::new(next() * w, next() * w, next() * w);
                let mid = at + v(wide);
                let points = [0; 3].map(|_| mid + v(1e-3));
                let normals = [0; 3].map(|_| (way + v(lean)).normalize().unwrap().get());
                // One in twenty may point any way.
                let turn = (k % 20 != 0 || lean < 0.1).then_some(0.05);
                Piece {
                    points,
                    normals,
                    turn,
                }
            })
            .collect();
        Side::new(pieces, 1e-5)
    }

    #[test]
    fn groups_let_go_only_what_every_pair_lets_go() {
        let mut seed = 7;
        let (mut faced, mut clear) = (0, 0);
        for n in 0..600 {
            let away = 0.012 * f64::from(n % 5) / 4.0;
            let lean = [0.05, 0.8, 2.0][n as usize % 3];
            let back = match n % 4 {
                0 => Vector3::new(0.0, 0.0, 1.0),
                1 => Vector3::new(1.0, 0.0, 0.0),
                _ => Vector3::new(0.0, 0.0, -1.0),
            };
            let up = Vector3::new(0.0, 0.0, 1.0);
            let a = side(&mut seed, Point3::new(0.0, 0.0, 0.0), 6e-3, up, lean);
            let b = side(&mut seed, Point3::new(0.0, 0.0, away), 6e-3, back, lean);
            for (p, q, same, reach) in [(&a, &b, false, 3e-3), (&a, &a, true, 1e-3)] {
                let off = p.off + q.off;
                let every = p.pieces.iter().enumerate().any(|(i, x)| {
                    q.pieces.iter().enumerate().any(|(j, y)| {
                        !(same && i == j) && x.may_face(y, off) && x.within(y, reach + off)
                    })
                });
                assert_eq!(p.may_face(q, same, reach).is_some(), every, "{n} {same}");
                *if every { &mut faced } else { &mut clear } += 1;
            }
        }
        assert!(faced > 100 && clear > 100, "{faced} {clear}");
    }
}
