//! A body's narrow gaps (ryumfg 1.B): pairs of its faces that face each
//! other across less than a limit. The kernel's thin pass measures them.
//! It leaves some pairs open, and those that certainly can't face each
//! other are let go here: by a mesh whose triangles' normals are known
//! within a certified turn.

use crate::doc::id::Id;
use crate::error::{Code, Error, Result};
use crate::mfg::corners::Seen;
use crate::mfg::facts::{At, array};
use ryukei::geom::{Point3, Surface, Vector3};
use ryukei::interval::Interval;
use ryukei::measure::{MeshTree, Thin, ThinKind, ThinOptions, thin_with};
use ryukei::mesh::{MeshParams, tessellate_with};
use ryukei::tol::LINEAR_RESOLUTION;
use ryukei::topo::{Body, FaceId, VertexId};
use ryumfg::{Gap, Gaps, Unsure};
use std::collections::{BTreeMap, BTreeSet};

/// Two sides face each other when their outward normals are at least this
/// far apart, radians: 120 degrees, as the kernel's thin pass has it.
const FACING: f64 = 2.0 * std::f64::consts::FRAC_PI_3;

/// The mesh's chord, metres.
const CHORD: f64 = 1e-4;

/// How far its normal may turn across one triangle, radians.
const TURN: f64 = 0.1;

/// Two sides nearer to parallel than this don't close in on each other.
const PARALLEL: f64 = 1e-9;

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
    tree: MeshTree,
    pieces: Vec<Piece>,
    /// How far the face may be from it.
    off: f64,
}

impl At<'_> {
    /// This solid's gaps narrower than `limit`, metres, where `seen` is
    /// what its holes and corners took.
    pub(super) fn gaps(&self, limit: f64, seen: &Seen, solid: &Id, out: &mut Gaps) -> Result<()> {
        let body = &self.b.body;
        // At the limit is clear, so what measures as the limit within the
        // resolution isn't asked for.
        let threshold = limit - LINEAR_RESOLUTION;
        let work = crate::work::work(self.job);
        let r = thin_with(body, &ThinOptions { threshold }, &work).map_err(|e| {
            crate::work::stopped(&e, self.job)
                .unwrap_or_else(|| Error::new(Code::Internal, format!("mfg check: {e}")))
        })?;
        let corners: BTreeMap<FaceId, BTreeSet<VertexId>> =
            body.faces().map(|f| (f, vertices(body, f))).collect();
        let touch = |a: FaceId, b: FaceId| a == b || !corners[&a].is_disjoint(&corners[&b]);
        let hole = |p: &[FaceId; 2]| p.iter().any(|f| seen.hole.contains(f));

        let (mut found, mut open): (Vec<Thin>, Vec<[FaceId; 2]>) = (Vec::new(), Vec::new());
        let mut pass = |why| *out.passed.entry(why).or_default() += 1;
        for t in r.thin {
            if hole(&t.faces) {
                continue;
            }
            match t.kind {
                ThinKind::Wall => {}
                // Where it is nearest they don't face; elsewhere they may.
                ThinKind::Narrow => open.push(t.faces),
                ThinKind::Gap if t.faces.iter().all(|f| seen.unsure.contains(f)) => {
                    pass("the sides of a wall that may be a hole's aren't taken for a slot's");
                }
                ThinKind::Gap if self.narrows(&t, &seen.round, &touch) => {
                    pass("where two walls close in on a rounded corner isn't taken for a slot");
                }
                ThinKind::Gap => found.push(t),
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
            !plain && !seen.hole.contains(f) && !seen.unsure.contains(f)
        });
        open.extend(alone.map(|f| [f, f]));
        for (pair, at) in self.may_face(&open, threshold)? {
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

        // Pairs whose sides touch are one slot, as its walls and the
        // rounding at their feet are.
        let same = |a: &Thin, b: &Thin| {
            let ([p, q], [r, s]) = (a.faces, b.faces);
            touch(p, r) && touch(q, s) || touch(p, s) && touch(q, r)
        };
        while let Some(first) = found.pop() {
            let mut slot = vec![first];
            let mut next = 0;
            while next < slot.len() {
                let (with, rest) = found.into_iter().partition(|t| same(&slot[next], t));
                slot.extend::<Vec<Thin>>(with);
                found = rest;
                next += 1;
            }
            let most = |t: &Thin| t.distance.value() + t.distance.bound();
            let least = slot
                .iter()
                .min_by(|a, b| {
                    let by = most(a).total_cmp(&most(b));
                    by.then_with(|| a.faces.cmp(&b.faces))
                })
                .expect("never empty");
            let faces: BTreeSet<FaceId> = slot.iter().flat_map(|t| t.faces).collect();
            let [p, q] = least.points;
            let lo = least.distance.value() - least.distance.bound();
            out.gaps.push(Gap {
                features: self.whose(faces.iter().copied(), solid),
                members: self.faces_named(faces.iter().copied()),
                at: array(p + (q - p) * 0.5),
                width: Interval::point(lo.max(0.0)).hull(Interval::point(most(least))),
            });
        }
        out.gaps.sort_by(|a, b| a.members.cmp(&b.members));
        Ok(())
    }

    /// Whether `t`'s sides are narrowest where one rounded corner joins
    /// them, and widen from there: a sharp angle, whose corner is judged by
    /// its radius. A slot's round end joins sides that run alongside each
    /// other.
    fn narrows(
        &self,
        t: &Thin,
        round: &BTreeSet<FaceId>,
        touch: &impl Fn(FaceId, FaceId) -> bool,
    ) -> bool {
        let body = &self.b.body;
        let surface = |f: FaceId| body.face(f).and_then(|f| body.surface(f.surface));
        let normal = |f: FaceId, p: Point3| {
            let s = surface(f)?;
            let at = s.project(p).param;
            Some(s.normal(at.0, at.1)?.get())
        };
        let [a, b] = t.faces;
        let (Some(m), Some(n)) = (normal(a, t.points[0]), normal(b, t.points[1])) else {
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
        let sides = self.sides(pairs)?;
        let mut out = Vec::new();
        for &[a, b] in pairs {
            self.job.check()?;
            let (Some(p), Some(q)) = (sides.get(&a), sides.get(&b)) else {
                out.push(([a, b], self.middle(&[a])));
                continue;
            };
            let near = p.tree.within(&q.tree, reach + p.off + q.off);
            let faces = |(i, j): &(u32, u32)| {
                let (x, y) = (&p.pieces[*i as usize], &q.pieces[*j as usize]);
                (a != b || i != j) && x.may_face(y, p.off + q.off)
            };
            if let Some((i, _)) = near.iter().find(|x| faces(x)) {
                out.push(([a, b], p.pieces[*i as usize].points[0]));
            }
        }
        Ok(out)
    }

    /// The faces of `pairs` meshed, those that mesh.
    fn sides(&self, pairs: &[[FaceId; 2]]) -> Result<BTreeMap<FaceId, Side>> {
        let body = &self.b.body;
        let want: BTreeSet<FaceId> = pairs.iter().flatten().copied().collect();
        let work = crate::work::work(self.job);
        let mesh = match tessellate_with(body, &MeshParams::new(CHORD, TURN), &work) {
            Ok(m) => m,
            Err(e) => match crate::work::stopped(&e, self.job) {
                Some(e) => return Err(e),
                None => return Ok(BTreeMap::new()),
            },
        };
        let side = |f: &ryukei::mesh::FaceMesh| {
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
                        // small as the chord, across or along.
                        _ => (thinnest(&points) > 2.0 * off).then_some(TURN),
                    };
                    Piece {
                        points,
                        normals: c.map(|c| c.normal.get()),
                        turn,
                    }
                })
                .collect();
            Some((
                f.face,
                Side {
                    tree: MeshTree::new(pieces.iter().map(|p| p.points).collect()),
                    pieces,
                    off,
                },
            ))
        };
        Ok(mesh
            .faces
            .iter()
            .filter(|f| want.contains(&f.face))
            .filter_map(side)
            .collect())
    }
}

impl Piece {
    /// Whether somewhere on `self` and `o` a normal may point across open
    /// space at the other's, where either surface is within `off` of its
    /// triangle, both together.
    fn may_face(&self, o: &Piece, off: f64) -> bool {
        let (Some(a), Some(b)) = (self.turn, o.turn) else {
            return true;
        };
        let turn = |m: Vector3, n: Vector3| ryukei::math::atan2(m.cross(n).length(), m.dot(n));
        // Each normal is within its turn of every corner's.
        let opposed = |m: &Vector3| {
            o.normals
                .iter()
                .all(|n| turn(*m, *n) + a + b >= FACING - 1e-9)
        };
        if !self.normals.iter().all(opposed) {
            return false;
        }
        // The other has to be out in front of it: of all its corners, and
        // so of all its points.
        self.looks_at(o, a, off) && o.looks_at(self, b, off)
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
