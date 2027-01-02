//! The intersection table: every vertex and edge piece where a boolean's
//! operands meet, computed once and shared by every face that uses it.
//!
//! Faces of different operands whose boxes overlap are intersected
//! ([`face_face`]), every edge is cut with every other operand's face it
//! may meet ([`curve_surface`], placed by [`Places`]), and every
//! vertex is placed on the faces it may touch. The points these give
//! (edge hits, the ends of the stretches where faces meet, the starts of
//! closed stretches, the rims of coincident faces, touching points, the
//! operands' own vertices, and with three or more operands the points
//! where a stretch crosses a third operand's face) are clustered into
//! global vertices by an explicit rule: two points are one vertex when
//! they are closer than the sum of their tolerances (never two vertices
//! of one operand).
//!
//! Each edge and each stretch is a carrier: it is cut at the global
//! vertices on it into pieces. Carriers known to run together (a stretch
//! along an edge, an edge lying along another operand's edge, two
//! stretches on one curve) share their vertices, and their pieces between
//! the same two vertices are one global edge, which takes the curve of
//! its first member (an edge before a stretch, the target before a tool).
//!
//! Each face then has its boundary as global edges in loop order, and the
//! global edges that lie inside it: the stretches inside it, and other
//! operands' edges lying in it. Every one of them has a pcurve on it.

use super::places::Places;
use super::{EdgeRef, FaceRef, Fail, VertexRef, face_tolerance};
use crate::geom::{Box3, Curve, Curve2, Point2, Point3, Surface};
use crate::intersect::broad::BoxTree;
use crate::intersect::{
    CurveHit, FaceMeet, Failure, Place, curve_surface_in, face_box, face_face_by,
};
use crate::intersect::{Glued, Seams};
use crate::tol::LINEAR_RESOLUTION;
use crate::topo::{Body, FaceId, Sense};
use crate::work::Meter;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// Rounding slack on the clustering rule, as in [`crate::intersect`].
const SLACK: f64 = 1e-10;

/// A global vertex.
pub(crate) type GvId = usize;
/// A global edge.
pub(crate) type GeId = usize;

/// A vertex where operands meet, or an operand's own.
#[derive(Clone, Debug)]
pub(crate) struct Gv {
    pub(crate) point: Point3,
    /// Covers every point clustered into it.
    pub(crate) tolerance: f64,
    /// The operands' vertices it is, in order.
    pub(crate) originals: Vec<VertexRef>,
    /// The faces it was found on (by an edge hit, a stretch end, a touch).
    pub(crate) faces: BTreeSet<FaceRef>,
}

/// Where a global edge comes from: a piece of an operand's edge, or of a
/// stretch where two faces meet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Member {
    Edge(EdgeRef),
    Stretch { pair: usize, index: usize },
}

/// An edge where operands meet, or a piece of an operand's edge.
#[derive(Clone, Debug)]
pub(crate) struct Ge {
    pub(crate) start: GvId,
    pub(crate) end: GvId,
    pub(crate) curve: Curve,
    /// Increasing, from `start` to `end`.
    pub(crate) interval: [f64; 2],
    pub(crate) tolerance: f64,
    /// Every carrier piece it stands for, its own first.
    pub(crate) members: Vec<Member>,
    /// Its pcurve on every face it bounds or lies in: a curve and the
    /// affine map from `curve`'s parameter to its own.
    pub(crate) pcurves: BTreeMap<FaceRef, (Curve2, [f64; 2])>,
}

/// One loop of a face's boundary.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Boundary {
    /// Global edges in loop order, each with the sense the loop runs it.
    Arcs(Vec<(GeId, Sense)>),
    /// A lone vertex.
    Lone(GvId),
}

/// What a face holds once everything is cut.
#[derive(Clone, Debug, Default)]
pub(crate) struct FaceWork {
    pub(crate) loops: Vec<Boundary>,
    /// Global edges inside the face, in order.
    pub(crate) interior: Vec<GeId>,
    /// Isolated vertices inside the face: points where another operand
    /// touches it.
    pub(crate) nodes: Vec<GvId>,
}

/// Faces of two operands on one surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Coincidence {
    pub(crate) a: FaceRef,
    pub(crate) b: FaceRef,
    /// The surfaces' natural normals agree.
    pub(crate) same: bool,
}

/// Everything where the operands meet.
#[derive(Clone, Debug, Default)]
pub(crate) struct Table {
    pub(crate) vertices: Vec<Gv>,
    pub(crate) edges: Vec<Ge>,
    /// Every face of every operand.
    pub(crate) faces: BTreeMap<FaceRef, FaceWork>,
    pub(crate) coincident: Vec<Coincidence>,
    /// The faces of each pair intersected, in pair order.
    pub(crate) pairs: Vec<(FaceRef, FaceRef)>,
    /// Each vertex put on a face its tolerance may not reach: where it
    /// bounds what is kept of that face, `build` widens it to.
    pub(crate) off: Vec<(GvId, FaceRef)>,
    /// The edges where a tool meets another operand, any of whose such
    /// curves the samples along its section missed
    /// or that was taken for a touch along an edge
    /// ([`crate::intersect::Stretch`]'s `unsampled`), whatever else the
    /// edges stand for. All of the tool's, not that curve's alone: without
    /// it the tool's cut failed or came out wrong, so with it the whole cut
    /// is new, and where it goes wrong may be on an edge of any of them.
    pub(crate) suspect: BTreeSet<GeId>,
    /// The ones of them where the curve found again was taken for a touch
    /// along an edge (`Stretch::regained`, #2592).
    pub(crate) regained: BTreeSet<GeId>,
    /// The faces of different operands where a curve they cross along was
    /// taken for a touch ([`FaceMeet::Meet`]'s `skipped`): the pieces there
    /// are held to their own edges ([`super::classify::contradicted`]).
    pub(crate) skipped: Vec<(FaceRef, FaceRef)>,
    /// The edges along a curve that passes a touch without the touch's
    /// vertex on it, in a first look: sound or not, by how far past it the
    /// curve runs (#2939).
    pub(crate) passing: BTreeSet<GeId>,
    /// Built for one body's listed pairs (a self-union), not operands.
    pub(crate) one: bool,
}

impl Table {
    /// Whether an edge is where another operand's face meets a cone.
    pub(crate) fn on_a_cone(&self, ops: &[Body], g: GeId) -> bool {
        let cone = |f: FaceRef| {
            let b = &ops[f.op];
            matches!(b.surfaces[b.faces[f.face].surface], Surface::Cone(_))
        };
        self.edges[g].members.iter().any(|m| match *m {
            Member::Stretch { pair, .. } => {
                let (a, b) = self.pairs[pair];
                cone(a) || cone(b)
            }
            Member::Edge(_) => false,
        })
    }

    /// Whether an edge's cut is looked at again: a [`Table::suspect`] one,
    /// or in a second look any where operands meet, since what that builds
    /// stands in for a refusal, this one's perhaps (#2337).
    pub(crate) fn watched(&self, g: GeId, m: &Meter) -> bool {
        let met = |m: &Member| matches!(m, Member::Stretch { .. });
        self.suspect.contains(&g) || (m.in_second_look() && self.edges[g].members.iter().any(met))
    }
}

/// Two faces' meeting, as [`face_face`] gave it.
struct Pair {
    a: FaceRef,
    b: FaceRef,
    meet: FaceMeet,
}

/// Where an edge meets another operand's face.
#[derive(Clone, Copy, Debug)]
struct Hit {
    edge: EdgeRef,
    t: f64,
    point: Point3,
    face: FaceRef,
    place: Place,
    radius: f64,
    /// The edge touches the face, coming back to the side it was on.
    touch: bool,
}

/// An edge lying on another operand's face's surface over `range`, its
/// middle placed on the face.
#[derive(Clone, Copy, Debug)]
struct OnHit {
    edge: EdgeRef,
    range: [f64; 2],
    face: FaceRef,
    place: Place,
}

/// An operand's vertex on another operand's face.
#[derive(Clone, Copy, Debug)]
struct Touch {
    vertex: VertexRef,
    face: FaceRef,
    place: Place,
    /// The vertex's distance from the face's surface: up to both their
    /// tolerances, so it may pass the vertex's own.
    off: f64,
}

/// Two stretches of one pair crossing: where the faces' surfaces touch
/// and the curves they meet in cross.
#[derive(Clone, Copy, Debug)]
struct Cross {
    pair: usize,
    stretches: [usize; 2],
    point: Point3,
    tolerance: f64,
}

/// A stretch crossing a third operand's face.
#[derive(Clone, Copy, Debug)]
struct Triple {
    pair: usize,
    index: usize,
    point: Point3,
    face: FaceRef,
    /// How far off another crossing of the same three faces is proved to be
    /// of the same point ([`super::corner::same_within`]), 0 if none is.
    alone: f64,
}

/// A point to cluster into a global vertex, by priority: an operand's
/// vertex, an edge hit, then the rest.
#[derive(Clone, Copy, Debug)]
enum Cand {
    Vertex(VertexRef),
    Hit(usize),
    End {
        pair: usize,
        index: usize,
        end: usize,
    },
    Closed {
        pair: usize,
        index: usize,
    },
    Rim {
        pair: usize,
        rim: usize,
        end: usize,
    },
    Contact {
        pair: usize,
        index: usize,
    },
    Triple(usize),
    Cross(usize),
}

/// A curve the table cuts: an operand's edge or a stretch.
#[derive(Clone, Debug)]
struct Carrier {
    member: Member,
    curve: Curve,
    range: [f64; 2],
    closed: bool,
    tolerance: f64,
    /// Global vertices on it, by parameter.
    points: Vec<(f64, GvId)>,
}

/// A piece of a carrier between two of its vertices.
#[derive(Clone, Copy, Debug)]
struct Piece {
    carrier: usize,
    range: [f64; 2],
    start: GvId,
    end: GvId,
}

/// Which faces the table meets with which: a boolean's faces of
/// different operands, or a self-union's listed pairs of one body's faces
/// (design 299), each with its faces in face order.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Scope<'a> {
    Operands,
    Pairs(&'a BTreeSet<(FaceId, FaceId)>),
}

impl Scope<'_> {
    /// Whether faces `a` and `b` are met.
    fn faces(&self, a: FaceRef, b: FaceRef) -> bool {
        match self {
            Scope::Operands => a.op != b.op,
            Scope::Pairs(set) => {
                a.op == b.op && set.contains(&(a.face.min(b.face), a.face.max(b.face)))
            }
        }
    }

    /// Whether an entity bounding the faces `of` is met with face `f`:
    /// of another operand, or (in one body) not bounding `f` and bounding
    /// a face listed with it.
    fn entity(&self, op: usize, of: &[FaceId], f: FaceRef) -> bool {
        match self {
            Scope::Operands => op != f.op,
            Scope::Pairs(_) => {
                op == f.op
                    && !of.contains(&f.face)
                    && of.iter().any(|&a| self.faces(FaceRef { op, face: a }, f))
            }
        }
    }
}

/// The faces an edge's fins are on.
fn edge_faces(b: &Body, e: crate::topo::EdgeId) -> Vec<FaceId> {
    b.edge_fins(e)
        .map(|fin| b.loops[b.fins[fin].loop_].face)
        .collect()
}

/// The faces a vertex bounds: its edges' faces, or its lone loop's.
fn vertex_faces(b: &Body, v: crate::topo::VertexId) -> Vec<FaceId> {
    let mut out: Vec<FaceId> = b
        .vertex_edges(v)
        .into_iter()
        .flat_map(|e| edge_faces(b, e))
        .collect();
    out.extend(
        b.loops()
            .filter(|&l| b.loops[l].vertex == Some(v))
            .map(|l| b.loops[l].face),
    );
    out.sort_unstable();
    out.dedup();
    out
}

/// Builds the table for `ops`, the target first.
pub(crate) fn build(ops: &[Body], m: &Meter) -> Result<Table, Fail> {
    build_in(ops, Scope::Operands, m)
}

/// Builds the table for `ops` within `scope`.
pub(crate) fn build_in(ops: &[Body], scope: Scope, m: &Meter) -> Result<Table, Fail> {
    build_capped(ops, scope, None, None, None, m)
}

/// [`build_in`] for one body whose pairs in `seams` are known to meet
/// along those curves (the re-trim's kept faces tangent along an edge of
/// its input, design 551, #652). Only the tests call it: the re-trim
/// builds its table through [`build_capped`] (plan 25.D).
#[cfg(test)]
pub(crate) fn build_seamed(
    ops: &[Body],
    scope: Scope,
    seams: &Seams,
    m: &Meter,
) -> Result<Table, Fail> {
    build_capped(ops, scope, None, Some(seams), None, m)
}

/// The units a pair with known seams is first traced under, before it is
/// met along them: a pair settling within them settles as before.
const SEAM_TRACE_FIRST: u64 = 1 << 16;

/// [`build_in`], each face pair met under `pair`'s cap when given (a
/// file's union, #550; a re-trim's table, plan 25.D), and the pairs in `seams` met along them where
/// their first trace fails. A pair withheld there is traced whole, unless
/// every one of its seams is tangent all along (`Seam::smooth`, plan
/// 26.A): it answers `Uncertain` as its meeting along them did. Pairs of
/// different operands in `glued` (a glued unite's, ryukei 37) are met
/// along their seams first, with no first trace, and traced whole where
/// withheld: a glue is a hint, never a refusal.
pub(crate) fn build_capped(
    ops: &[Body],
    scope: Scope,
    pair: Option<crate::work::Scope>,
    seams: Option<&Seams>,
    glued: Option<&Glued>,
    m: &Meter,
) -> Result<Table, Fail> {
    let faces: Vec<FaceRef> = ops
        .iter()
        .enumerate()
        .flat_map(|(op, b)| b.faces().map(move |face| FaceRef { op, face }))
        .collect();
    let face_boxes: Vec<(Box3, usize)> = faces
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let b = &ops[f.op];
            (face_box(b, f.face).grow(face_tolerance(b, f.face)), i)
        })
        .collect();
    let tree = BoxTree::new(face_boxes.clone());
    let face_pairs: Vec<(usize, usize)> = tree
        .self_pairs()
        .into_iter()
        .filter(|&(i, j)| scope.faces(faces[i], faces[j]))
        .collect();
    let places = Places::new(ops, &faces);
    let place = |f: [FaceRef; 2]| {
        let places = &places;
        move |k: usize, uv: Point2, slack: f64| places.place(f[k], uv, slack)
    };
    // Every pair's meeting, in pair order.
    let pairs: Vec<Pair> = m
        .par_map(&face_pairs, |m, &(i, j)| {
            let (a, b) = (faces[i], faces[j]);
            let meet = |m: &Meter| -> Result<FaceMeet, Failure> {
                let trace =
                    |m: &Meter| face_face_by(places.face(a), places.face(b), &place([a, b]), m);
                if a.op != b.op {
                    let ka = (a.op, a.face);
                    let kb = (b.op, b.face);
                    let (key, flip) = if ka <= kb {
                        ((ka, kb), false)
                    } else {
                        ((kb, ka), true)
                    };
                    if let Some(known) = glued.and_then(|g| g.get(&key)) {
                        let (x, y) = if flip { (b, a) } else { (a, b) };
                        // Along the glue's seams first, no first trace
                        // (design 1739, Decision 3); traced whole where
                        // withheld, never refused for being smooth
                        // (Decision 4).
                        return match crate::intersect::known_seam_by(
                            places.face(x),
                            places.face(y),
                            known,
                            &place([x, y]),
                            m,
                        ) {
                            Ok(meet) if !flip => Ok(meet),
                            Ok(meet) => Ok(meet.swapped()),
                            Err(_) => trace(m),
                        };
                    }
                }
                let key = (a.face.min(b.face), a.face.max(b.face));
                let known = seams.filter(|_| a.op == b.op).and_then(|s| s.get(&key));
                let Some(known) = known else {
                    return trace(m);
                };
                // Traced first under a small cap, so a pair that settles
                // there settles as before; then along its seams; then
                // traced whole (#652), unless every seam is tangent all
                // along (plan 26.A).
                if let Ok(meet) = m.capped_by(SEAM_TRACE_FIRST, || trace(m)) {
                    return Ok(meet);
                }
                let (x, y) = if a.face == key.0 { (a, b) } else { (b, a) };
                match crate::intersect::known_seam_by(
                    places.face(x),
                    places.face(y),
                    known,
                    &place([x, y]),
                    m,
                ) {
                    Ok(meet) if x.face == a.face => Ok(meet),
                    Ok(meet) => Ok(meet.swapped()),
                    // Tangent all along every seam, and withheld: the
                    // faces cross through a curve of tangency, which no
                    // trace certifies, and the first trace has tried
                    // (design 1213, plan 26.A).
                    Err(e) if known.iter().all(|s| s.smooth) => Err(e),
                    Err(_) => trace(m),
                }
            };
            let meet = match pair {
                Some(s) => m.capped(s, || meet(m)),
                None => meet(m),
            }
            .map_err(|e| fail(e, a, b))?;
            Ok(Pair { a, b, meet })
        })
        // The first failure in order, not the first a thread found.
        .into_iter()
        .collect::<Result<_, _>>()?;
    // Edges against other operands' faces.
    let edges: Vec<EdgeRef> = ops
        .iter()
        .enumerate()
        .flat_map(|(op, b)| b.edges().map(move |edge| EdgeRef { op, edge }))
        .collect();
    let edge_boxes: Vec<(Box3, usize)> = edges
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let b = &ops[e.op];
            let x = &b.edges[e.edge];
            (
                b.curves[x.curve]
                    .bounds(x.interval)
                    .grow(x.tolerance.get().max(LINEAR_RESOLUTION)),
                i,
            )
        })
        .collect();
    let edge_faces: Vec<(usize, usize)> = BoxTree::new(edge_boxes)
        .pairs_with(&tree)
        .into_iter()
        .filter(|&(i, j)| {
            let e = edges[i];
            let of = match scope {
                Scope::Operands => Vec::new(),
                Scope::Pairs(_) => edge_faces(&ops[e.op], e.edge),
            };
            scope.entity(e.op, &of, faces[j])
        })
        .collect();
    let found: Vec<(Vec<Hit>, Vec<OnHit>)> = m
        .par_map(&edge_faces, |m, &(i, j)| {
            edge_hits(ops, edges[i], faces[j], &places, m)
        })
        // The first failure in order, not the first a thread found.
        .into_iter()
        .collect::<Result<_, _>>()?;
    let mut hits = Vec::new();
    let mut ons = Vec::new();
    for (h, o) in found {
        hits.extend(h);
        ons.extend(o);
    }
    // Vertices on other operands' faces.
    let verts: Vec<VertexRef> = ops
        .iter()
        .enumerate()
        .flat_map(|(op, b)| b.vertices().map(move |vertex| VertexRef { op, vertex }))
        .collect();
    let vert_boxes: Vec<(Box3, usize)> = verts
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let x = &ops[v.op].vertices[v.vertex];
            (Box3::from_point(x.point).grow(x.tolerance.get()), i)
        })
        .collect();
    let vert_faces: Vec<(usize, usize)> = BoxTree::new(vert_boxes)
        .pairs_with(&tree)
        .into_iter()
        .filter(|&(i, j)| {
            let v = verts[i];
            let of = match scope {
                Scope::Operands => Vec::new(),
                Scope::Pairs(_) => vertex_faces(&ops[v.op], v.vertex),
            };
            scope.entity(v.op, &of, faces[j])
        })
        .collect();
    let touches: Vec<Touch> = m
        .par_map(&vert_faces, |_, &(i, j)| {
            touch(ops, verts[i], faces[j], &places)
        })
        // The first failure in order, not the first a thread found.
        .into_iter()
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .flatten()
        .collect();
    // Stretches crossing a third operand's faces.
    let triples = if ops.len() >= 3 || matches!(scope, Scope::Pairs(_)) {
        triple_points(ops, &pairs, &faces, (&tree, &places), scope, m)?
    } else {
        Vec::new()
    };
    let crosses = crossings_of(ops, &pairs)?;
    let mut table = Table {
        pairs: pairs.iter().map(|p| (p.a, p.b)).collect(),
        one: matches!(scope, Scope::Pairs(_)),
        ..Table::default()
    };
    for p in &pairs {
        if let FaceMeet::Coincident { same, .. } = p.meet {
            table.coincident.push(Coincidence {
                a: p.a,
                b: p.b,
                same,
            });
        }
    }
    // Cluster every point into global vertices.
    let (cands, points, joins) = candidates(ops, &pairs, &hits, &triples, &crosses);
    // Two vertices of one operand are never one, but for a self-union's
    // body: there two closer than their tolerances are one point (an edge
    // between them shorter than that is collapsed, as healing collapses
    // one), since the body's faces may meet anywhere.
    let apart = |a: VertexRef, b: VertexRef| match scope {
        Scope::Operands => a.op == b.op,
        Scope::Pairs(_) => a == b,
    };
    let same = same_triples(&cands, &pairs, &triples);
    let cluster = clusters(&cands, &points, &joins, &same, apart);
    let mut gv_of = vec![0; cands.len()];
    let mut roots: BTreeMap<usize, GvId> = BTreeMap::new();
    for (i, &r) in cluster.iter().enumerate() {
        let next = roots.len();
        let g = *roots.entry(r).or_insert(next);
        gv_of[i] = g;
    }
    let mut gvs: Vec<Option<Gv>> = vec![None; roots.len()];
    for (i, c) in cands.iter().enumerate() {
        let (p, radius) = points[i];
        let g = gvs[gv_of[i]].get_or_insert_with(|| Gv {
            point: p,
            tolerance: radius,
            originals: Vec::new(),
            faces: BTreeSet::new(),
        });
        g.tolerance = g.tolerance.max(radius + g.point.distance(p));
        match *c {
            Cand::Vertex(v) => g.originals.push(v),
            Cand::Hit(h) => {
                g.faces.insert(hits[h].face);
            }
            Cand::End { pair, .. } | Cand::Closed { pair, .. } | Cand::Contact { pair, .. } => {
                g.faces.insert(pairs[pair].a);
                g.faces.insert(pairs[pair].b);
            }
            Cand::Rim { pair, .. } => {
                g.faces.insert(pairs[pair].a);
                g.faces.insert(pairs[pair].b);
            }
            Cand::Triple(t) => {
                let tr = &triples[t];
                g.faces.insert(pairs[tr.pair].a);
                g.faces.insert(pairs[tr.pair].b);
                g.faces.insert(tr.face);
            }
            Cand::Cross(x) => {
                g.faces.insert(pairs[crosses[x].pair].a);
                g.faces.insert(pairs[crosses[x].pair].b);
            }
        }
    }
    table.vertices = gvs.into_iter().map(|g| g.expect("a cluster")).collect();
    let vertex_gv: BTreeMap<VertexRef, GvId> = cands
        .iter()
        .enumerate()
        .filter_map(|(i, c)| match c {
            Cand::Vertex(v) => Some((*v, gv_of[i])),
            _ => None,
        })
        .collect();
    // Carriers and the vertices on them.
    let mut carriers: Vec<Carrier> = Vec::new();
    let mut edge_carrier: BTreeMap<EdgeRef, usize> = BTreeMap::new();
    for &e in &edges {
        let b = &ops[e.op];
        let x = &b.edges[e.edge];
        edge_carrier.insert(e, carriers.len());
        let mut points = vec![(
            x.interval[0],
            vertex_gv[&VertexRef {
                op: e.op,
                vertex: x.start,
            }],
        )];
        // Only a whole period wraps round; a closed edge on a clamped
        // curve whose ends meet has its vertex at both ends.
        let curve = &b.curves[x.curve];
        let closed = x.start == x.end && whole_period(curve, x.interval);
        if !closed {
            points.push((
                x.interval[1],
                vertex_gv[&VertexRef {
                    op: e.op,
                    vertex: x.end,
                }],
            ));
        }
        carriers.push(Carrier {
            member: Member::Edge(e),
            curve: curve.clone(),
            range: x.interval,
            closed,
            tolerance: x.tolerance.get(),
            points,
        });
    }
    let mut stretch_carrier: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    for (pi, p) in pairs.iter().enumerate() {
        if let FaceMeet::Meet { stretches, .. } = &p.meet {
            for (k, s) in stretches.iter().enumerate() {
                stretch_carrier.insert((pi, k), carriers.len());
                carriers.push(Carrier {
                    member: Member::Stretch { pair: pi, index: k },
                    curve: s.curve.clone(),
                    range: s.range,
                    closed: whole_period(&s.curve, s.range),
                    tolerance: s.tolerance,
                    points: Vec::new(),
                });
            }
        }
    }
    // Edges' touches, and their vertices.
    let mut touched: Vec<(usize, GvId)> = Vec::new();
    for (i, c) in cands.iter().enumerate() {
        let g = gv_of[i];
        match *c {
            Cand::Vertex(_) => {}
            Cand::Hit(h) => {
                let hit = &hits[h];
                carriers[edge_carrier[&hit.edge]].points.push((hit.t, g));
                if let Place::OnEdge(e) = hit.place {
                    let other = edge_carrier[&EdgeRef {
                        op: hit.face.op,
                        edge: e,
                    }];
                    add_point(&mut carriers[other], hit.point, g, &table.vertices);
                }
                if hit.touch {
                    touched.push((h, g));
                }
            }
            Cand::End { pair, index, end } => {
                let c = stretch_carrier[&(pair, index)];
                let t = carriers[c].range[end];
                carriers[c].points.push((t, g));
            }
            // A closed stretch's start is a vertex only if nothing else
            // is on it: see below.
            Cand::Closed { .. } => {}
            Cand::Rim { pair, rim, end } => {
                let p = &pairs[pair];
                let FaceMeet::Coincident { rims, .. } = &p.meet else {
                    unreachable!("rims only of coincident faces")
                };
                let r = &rims[rim];
                let of = if r.of == 0 { p.a } else { p.b };
                let c = edge_carrier[&EdgeRef {
                    op: of.op,
                    edge: r.edge,
                }];
                carriers[c].points.push((r.range[end], g));
                let other = if r.of == 0 { p.b } else { p.a };
                if let Place::OnEdge(e) = r.place {
                    let oc = edge_carrier[&EdgeRef {
                        op: other.op,
                        edge: e,
                    }];
                    add_point(&mut carriers[oc], points[i].0, g, &table.vertices);
                }
            }
            Cand::Contact { pair, index } => {
                let p = &pairs[pair];
                let FaceMeet::Meet { contacts, .. } = &p.meet else {
                    unreachable!("contacts only of meeting faces")
                };
                for (k, f) in [p.a, p.b].into_iter().enumerate() {
                    if let Place::OnEdge(e) = contacts[index].places[k] {
                        let c = edge_carrier[&EdgeRef { op: f.op, edge: e }];
                        add_point(&mut carriers[c], points[i].0, g, &table.vertices);
                    }
                }
            }
            Cand::Triple(t) => {
                let tr = &triples[t];
                let c = stretch_carrier[&(tr.pair, tr.index)];
                add_point(&mut carriers[c], tr.point, g, &table.vertices);
            }
            Cand::Cross(x) => {
                let cr = &crosses[x];
                for k in cr.stretches {
                    let c = stretch_carrier[&(cr.pair, k)];
                    add_point(&mut carriers[c], cr.point, g, &table.vertices);
                }
            }
        }
    }
    // An edge touching a face is within tolerance of its surface, but the
    // curve where a face beside the edge meets it may pass the touch
    // further off, the more the more nearly the two faces are tangent, and
    // past the reach face-face cuts it at: 20 nm off a cone 9 nm away
    // (#2352). The touch's vertex reaches it all the same, so it is on it,
    // or the outline along the edge and back along the curve crosses
    // itself between the vertices either side. Joined there, faces that
    // only pass near one another can touch at a vertex, which refuses
    // cuts that are right without it: so a second look's rule, and the
    // first look's body is judged along such a curve (#2939).
    let mut passed: BTreeSet<usize> = BTreeSet::new();
    for (h, g) in touched {
        let hit = &hits[h];
        let beside = self::edge_faces(&ops[hit.edge.op], hit.edge.edge);
        let side = |f: FaceRef| f.op == hit.edge.op && beside.contains(&f.face);
        for (pi, p) in pairs.iter().enumerate() {
            if !(p.a == hit.face && side(p.b) || p.b == hit.face && side(p.a)) {
                continue;
            }
            let FaceMeet::Meet { stretches, .. } = &p.meet else {
                continue;
            };
            for (k, s) in stretches.iter().enumerate() {
                let reach = table.vertices[g].tolerance + SLACK;
                // At an end, the end's own vertex is there.
                if s.range
                    .iter()
                    .all(|&t| s.curve.point(t).distance(hit.point) > 2.0 * reach)
                {
                    let c = stretch_carrier[&(pi, k)];
                    let at = new_point(&carriers[c], hit.point, g, &table.vertices);
                    if let Some(t) = at {
                        if m.may_look_again() {
                            carriers[c].points.push((t, g));
                        } else {
                            passed.insert(c);
                        }
                    }
                }
            }
        }
    }
    // A touch allows the face's tolerance besides the vertex's, so a vertex
    // may be on a face its own tolerance doesn't reach (#2314).
    for t in &touches {
        let g = vertex_gv[&t.vertex];
        let v = &table.vertices[g];
        let at = ops[t.vertex.op].vertices[t.vertex.vertex].point;
        if t.off + v.point.distance(at) > v.tolerance {
            table.off.push((g, t.face));
        }
    }
    for t in &touches {
        if let Place::OnEdge(e) = t.place {
            let c = edge_carrier[&EdgeRef {
                op: t.face.op,
                edge: e,
            }];
            let g = vertex_gv[&t.vertex];
            add_point(
                &mut carriers[c],
                table.vertices[g].point,
                g,
                &table.vertices,
            );
        }
    }
    // Carriers that run together share their vertices.
    let mut related: Vec<(usize, usize)> = Vec::new();
    for (pi, p) in pairs.iter().enumerate() {
        match &p.meet {
            FaceMeet::Meet { stretches, .. } => {
                for (k, s) in stretches.iter().enumerate() {
                    for (side, f) in [p.a, p.b].into_iter().enumerate() {
                        if let Place::OnEdge(e) = s.places[side] {
                            related.push((
                                stretch_carrier[&(pi, k)],
                                edge_carrier[&EdgeRef { op: f.op, edge: e }],
                            ));
                        }
                    }
                }
            }
            FaceMeet::Coincident { rims, .. } => {
                for r in rims {
                    let (of, other) = if r.of == 0 { (p.a, p.b) } else { (p.b, p.a) };
                    if let Place::OnEdge(e) = r.place {
                        related.push((
                            edge_carrier[&EdgeRef {
                                op: of.op,
                                edge: r.edge,
                            }],
                            edge_carrier[&EdgeRef {
                                op: other.op,
                                edge: e,
                            }],
                        ));
                    }
                }
            }
        }
    }
    for o in &ons {
        if let Place::OnEdge(e) = o.place {
            related.push((
                edge_carrier[&o.edge],
                edge_carrier[&EdgeRef {
                    op: o.face.op,
                    edge: e,
                }],
            ));
        }
    }
    related.extend(stretches_together(&pairs, &stretch_carrier, &carriers));
    let wide = ons_together(
        ops,
        &pairs,
        &ons,
        &edge_carrier,
        &stretch_carrier,
        &carriers,
    );
    related.extend(wide.keys().copied());
    related.sort_unstable();
    related.dedup();
    share_points(&mut carriers, &related, &table.vertices);
    // A closed stretch with no vertex on it gets one at its start (and so
    // does every carrier running along it).
    for (i, c) in cands.iter().enumerate() {
        if let Cand::Closed { pair, index } = *c {
            let k = stretch_carrier[&(pair, index)];
            if carriers[k].points.is_empty() {
                let t = carriers[k].range[0];
                carriers[k].points.push((t, gv_of[i]));
            }
        }
    }
    share_points(&mut carriers, &related, &table.vertices);
    // A way round from a vertex back to it that doesn't close gets a
    // vertex halfway.
    let halves: Vec<(usize, f64, Point3)> = (0..carriers.len())
        .flat_map(|k| {
            open_loops(&carriers[k], &table.vertices)
                .into_iter()
                .map(move |(t, p)| (k, t, p))
        })
        .collect();
    for (k, t, point) in halves {
        let on = carried_by(ops, &pairs, carriers[k].member);
        carriers[k].points.push((t, table.vertices.len()));
        table.vertices.push(Gv {
            point,
            tolerance: carriers[k].tolerance.max(LINEAR_RESOLUTION),
            originals: Vec::new(),
            faces: on.into_iter().collect(),
        });
    }
    share_points(&mut carriers, &related, &table.vertices);
    // Pieces, and the global edges they make.
    let mut pieces: Vec<Piece> = Vec::new();
    let mut carrier_pieces: Vec<Vec<usize>> = vec![Vec::new(); carriers.len()];
    for (ci, c) in carriers.iter_mut().enumerate() {
        c.points
            .sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
        // A vertex repeated at one point of the carrier is one; the same
        // vertex again further along (a loop's ends meeting) is kept, but
        // a periodic carrier's own vertex coming back at the period's end
        // is its start again.
        let reach = c.tolerance.max(LINEAR_RESOLUTION) * 4.0 + SLACK;
        // Two points of one global vertex are one point within the
        // vertex's own tolerance too: a tolerant edge's ends reach that
        // far along an exact carrier running beside it (design 299).
        let gvs = &table.vertices;
        let within = |g: GvId| reach.max(gvs[g].tolerance + SLACK);
        let curve = c.curve.clone();
        c.points.dedup_by(|x, y| {
            x.1 == y.1 && curve.point(0.5 * (x.0 + y.0)).distance(curve.point(y.0)) <= within(x.1)
        });
        drop_coincident(&mut c.points, &curve, gvs);
        if c.closed && c.points.len() > 1 && c.points[c.points.len() - 1].1 == c.points[0].1 {
            c.points.pop();
        }
        let n = c.points.len();
        if n == 0 {
            continue;
        }
        let period = c.curve.period();
        let mut add = |range: [f64; 2], start: GvId, end: GvId| {
            carrier_pieces[ci].push(pieces.len());
            pieces.push(Piece {
                carrier: ci,
                range,
                start,
                end,
            });
        };
        if c.closed {
            let p = period.unwrap_or(c.range[1] - c.range[0]);
            for k in 0..n {
                let (t0, g0) = c.points[k];
                let (t1, g1) = if k + 1 < n {
                    c.points[k + 1]
                } else {
                    (c.points[0].0 + p, c.points[0].1)
                };
                add([t0, t1], g0, g1);
            }
        } else {
            // A piece from a vertex back to itself is a loop (a closed
            // curve's clamped ends) unless it is no length at all.
            let curve = c.curve.clone();
            for w in c.points.windows(2) {
                let mid = curve.point(0.5 * (w[0].0 + w[1].0));
                if w[0].1 != w[1].1 || mid.distance(curve.point(w[0].0)) > within(w[0].1) {
                    add([w[0].0, w[1].0], w[0].1, w[1].1);
                }
            }
        }
    }
    // A carrier takes a vertex up to four times its tolerance off, past
    // what the vertex's own covers (#2935): `build` widens those it keeps.
    for c in &carriers {
        for &(t, g) in &c.points {
            let v = &table.vertices[g];
            if c.curve.point(t).distance(v.point) > v.tolerance {
                let on = carried_by(ops, &pairs, c.member);
                table.off.extend(on.into_iter().map(|f| (g, f)));
            }
        }
    }
    let (piece_ge, gaps) = identify(&pieces, &carriers, &related, &wide, &table.vertices);
    let ge_count = piece_ge.iter().copied().max().map_or(0, |m| m + 1);
    let mut ges: Vec<Option<Ge>> = vec![None; ge_count];
    let suspects = operands_with(&pairs, |s| s.unsampled);
    let regained = operands_with(&pairs, |s| s.regained);
    table.skipped = pairs
        .iter()
        .filter(|p| p.a.op != p.b.op && matches!(p.meet, FaceMeet::Meet { skipped: true, .. }))
        .map(|p| (p.a, p.b))
        .collect();
    // Members in carrier order, so each edge's first member is the
    // lowest: carriers are made edges first, operand by operand.
    for (pi, piece) in pieces.iter().enumerate() {
        let c = &carriers[piece.carrier];
        let ge = ges[piece_ge[pi]].get_or_insert_with(|| Ge {
            start: piece.start,
            end: piece.end,
            curve: c.curve.clone(),
            interval: piece.range,
            tolerance: c.tolerance.max(LINEAR_RESOLUTION),
            members: Vec::new(),
            pcurves: BTreeMap::new(),
        });
        ge.tolerance = ge.tolerance.max(c.tolerance);
        ge.members.push(c.member);
        if let Member::Stretch { pair, .. } = c.member {
            let of = [pairs[pair].a.op, pairs[pair].b.op];
            if of.iter().any(|op| suspects.contains(op)) {
                table.suspect.insert(piece_ge[pi]);
            }
            if of.iter().any(|op| regained.contains(op)) {
                table.regained.insert(piece_ge[pi]);
            }
        }
        if passed.contains(&piece.carrier) {
            table.passing.insert(piece_ge[pi]);
        }
    }
    for (g, gap) in gaps {
        if let Some(ge) = &mut ges[g] {
            ge.tolerance = ge.tolerance.max(gap);
        }
    }
    table.edges = ges.into_iter().map(|g| g.expect("a piece")).collect();
    // Each face's boundary and what lies inside it.
    for &f in &faces {
        table.faces.insert(
            f,
            boundary(
                ops,
                f,
                &carriers,
                &carrier_pieces,
                &edge_carrier,
                &pieces,
                &piece_ge,
                &table.edges,
                &vertex_gv,
            ),
        );
    }
    let add_interior = |table: &mut Table, f: FaceRef, ge: GeId| {
        let work = table.faces.get_mut(&f).expect("every face has work");
        if !work.interior.contains(&ge) {
            work.interior.push(ge);
        }
    };
    for (pi, p) in pairs.iter().enumerate() {
        match &p.meet {
            FaceMeet::Meet {
                stretches,
                contacts,
                ..
            } => {
                for (k, s) in stretches.iter().enumerate() {
                    let c = stretch_carrier[&(pi, k)];
                    for (side, f) in [p.a, p.b].into_iter().enumerate() {
                        if s.places[side] == Place::Inside {
                            for &q in &carrier_pieces[c] {
                                add_interior(&mut table, f, piece_ge[q]);
                            }
                        } else if matches!(s.places[side], Place::OnEdge(_)) {
                            for &q in &carrier_pieces[c] {
                                let g = piece_ge[q];
                                if table.watched(g, m) && runs_apart(&table, f, g) {
                                    add_interior(&mut table, f, g);
                                }
                            }
                        }
                    }
                }
                // A contact is a point of each face it is inside, even
                // where it lies on the other's edge (a rim touching a
                // face): the faces meet there, and nowhere near.
                for (k, ct) in contacts.iter().enumerate() {
                    if ct.places.contains(&Place::Inside) {
                        let g = cands
                            .iter()
                            .position(|c| matches!(c, Cand::Contact { pair, index } if *pair == pi && *index == k))
                            .map(|i| gv_of[i])
                            .expect("a contact candidate");
                        for (f, place) in [p.a, p.b].into_iter().zip(ct.places) {
                            if place != Place::Inside {
                                continue;
                            }
                            let w = table.faces.get_mut(&f).expect("work");
                            if !w.nodes.contains(&g) {
                                w.nodes.push(g);
                            }
                        }
                    }
                }
            }
            FaceMeet::Coincident { rims, .. } => {
                for r in rims {
                    let (of, other) = if r.of == 0 { (p.a, p.b) } else { (p.b, p.a) };
                    if r.place != Place::Inside {
                        continue;
                    }
                    let c = edge_carrier[&EdgeRef {
                        op: of.op,
                        edge: r.edge,
                    }];
                    for &q in &carrier_pieces[c] {
                        if inside_range(&pieces[q], r.range, &carriers[c]) {
                            add_interior(&mut table, other, piece_ge[q]);
                        }
                    }
                }
            }
        }
    }
    // An edge lying on another operand's face's surface: each of its
    // pieces in the stretch, by its own middle (the stretch may run out of
    // the face and back).
    let mut jobs: Vec<(usize, FaceRef)> = Vec::new();
    for o in &ons {
        let c = edge_carrier[&o.edge];
        for &q in &carrier_pieces[c] {
            if inside_range(&pieces[q], o.range, &carriers[c]) && !jobs.contains(&(q, o.face)) {
                jobs.push((q, o.face));
            }
        }
    }
    let placed: Vec<Place> = m
        .par_map(&jobs, |_, &(q, f)| {
            let c = &carriers[pieces[q].carrier];
            let mid = c
                .curve
                .point((pieces[q].range[0] + pieces[q].range[1]) / 2.0);
            let fb = &ops[f.op];
            let surface = &fb.surfaces[fb.faces[f.face].surface];
            let (u, v) = surface.project(mid).param;
            let own = match c.member {
                Member::Edge(e) => face_of_edge(ops, e),
                Member::Stretch { pair, .. } => pairs[pair].a,
            };
            places
                .place(f, Point2::new(u, v), 0.0)
                .map_err(|e| fail(e, own, f))
        })
        // The first failure in order, not the first a thread found.
        .into_iter()
        .collect::<Result<_, _>>()?;
    for ((q, f), place) in jobs.into_iter().zip(placed) {
        if place == Place::Inside {
            add_interior(&mut table, f, piece_ge[q]);
        }
    }
    for t in &touches {
        if t.place == Place::Inside {
            let g = vertex_gv[&t.vertex];
            let w = table.faces.get_mut(&t.face).expect("work");
            if !w.nodes.contains(&g) {
                w.nodes.push(g);
            }
        }
    }
    // An edge on a face's boundary is not inside it too.
    for w in table.faces.values_mut() {
        let on: BTreeSet<GeId> = w
            .loops
            .iter()
            .flat_map(|l| match l {
                Boundary::Arcs(a) => a.iter().map(|x| x.0).collect(),
                Boundary::Lone(_) => Vec::new(),
            })
            .collect();
        w.interior.retain(|g| !on.contains(g));
    }
    // A vertex at the end of an arc of the face is not on its own, whether
    // another operand touches the face there or it is the face's own lone
    // loop: a cone's apex a cut's rulings run into is on those rulings
    // (#2285). Kept, the loop went to one of the pieces either side by
    // where the cone's seam lay, a vertex and an arc's end at once.
    let edges = &table.edges;
    for w in table.faces.values_mut() {
        let ends: BTreeSet<GvId> = w
            .loops
            .iter()
            .flat_map(|l| match l {
                Boundary::Arcs(a) => a.iter().map(|x| x.0).collect(),
                Boundary::Lone(_) => Vec::new(),
            })
            .chain(w.interior.iter().copied())
            .flat_map(|g| [edges[g].start, edges[g].end])
            .collect();
        w.nodes.retain(|g| !ends.contains(g));
        w.loops
            .retain(|l| !matches!(l, Boundary::Lone(g) if ends.contains(g)));
    }
    pcurves(ops, &pairs, &mut table, m)?;
    Ok(table)
}

/// The boolean's failure for an intersection failure between two faces.
fn fail(e: Failure, a: FaceRef, b: FaceRef) -> Fail {
    match e {
        Failure::Unsupported => Fail::Unsupported(a, b),
        Failure::Uncertain => Fail::Uncertain(a, b),
    }
}

/// A face of `f`'s operand that an edge bounds, for naming a failure.
fn face_of_edge(ops: &[Body], e: EdgeRef) -> FaceRef {
    let b = &ops[e.op];
    let fin = b.edges[e.edge].fin;
    FaceRef {
        op: e.op,
        face: b.loops[b.fins[fin].loop_].face,
    }
}

/// The largest tolerance of a face's edges, at least the resolution.
fn edge_tolerance(body: &Body, f: FaceId) -> f64 {
    let mut t = LINEAR_RESOLUTION;
    for l in body.face_loops(f) {
        for fin in body.loop_fins(l) {
            t = t.max(body.edges[body.fins[fin].edge].tolerance.get());
        }
    }
    t
}

/// Where edge `e` meets face `f` of another operand: its crossings and
/// touches on or in the face, and the stretches it lies on the surface.
fn edge_hits(
    ops: &[Body],
    e: EdgeRef,
    f: FaceRef,
    places: &Places,
    m: &Meter,
) -> Result<(Vec<Hit>, Vec<OnHit>), Fail> {
    let (eb, fb) = (&ops[e.op], &ops[f.op]);
    let x = &eb.edges[e.edge];
    let curve = &eb.curves[x.curve];
    let surface = &fb.surfaces[fb.faces[f.face].surface];
    let tol = x.tolerance.get().max(face_tolerance(fb, f.face));
    // The touch rule's reach is that of the edge's and the face's edges'
    // tolerances, not of a tolerant vertex elsewhere on the face: a touch
    // clustered into a vertex once would otherwise reach further each time
    // another touch is made on that face (#280).
    let reach = crate::tol::touch_reach(x.tolerance.get().max(edge_tolerance(fb, f.face)));
    let fail_here = |err: Failure| fail(err, face_of_edge(ops, e), f);
    let found = curve_surface_in(curve, x.interval, surface, tol, m).map_err(fail_here)?;
    let place_of = |p: Point3| -> Result<Place, Fail> {
        let (u, v) = surface.project(p).param;
        places.place(f, Point2::new(u, v), 0.0).map_err(fail_here)
    };
    let mut hits = Vec::new();
    let mut ons = Vec::new();
    // A touch is placed only to within rounding's reach of a double root,
    // more than the tolerance: one within the touch rule's length of the
    // edge's end is at that end.
    let snap = |t: f64, point: Point3, touch: bool| -> (f64, Point3) {
        if touch {
            for (end, v) in [(x.interval[0], x.start), (x.interval[1], x.end)] {
                let p = eb.vertices[v].point;
                if p.distance(point) <= reach {
                    return (end, p);
                }
            }
        }
        (t, point)
    };
    for h in found {
        match h {
            CurveHit::Point {
                t,
                point,
                before,
                after,
            } => {
                let touch = before == after;
                let (t, point) = snap(t, point, touch);
                let place = place_of(point)?;
                if place != Place::Outside {
                    hits.push(Hit {
                        edge: e,
                        t,
                        point,
                        face: f,
                        place,
                        // A touch is known only to within the rule's length.
                        radius: if touch { reach.max(tol) } else { tol },
                        touch,
                    });
                }
            }
            CurveHit::On { t: [t0, t1] } => {
                let mid = curve.point((t0 + t1) / 2.0);
                let place = place_of(mid)?;
                for t in [t0, t1] {
                    let point = curve.point(t);
                    let at = place_of(point)?;
                    if at != Place::Outside {
                        hits.push(Hit {
                            edge: e,
                            t,
                            point,
                            face: f,
                            place: at,
                            radius: tol,
                            touch: false,
                        });
                    }
                }
                if place != Place::Outside {
                    ons.push(OnHit {
                        edge: e,
                        range: [t0, t1],
                        face: f,
                        place,
                    });
                }
            }
        }
    }
    Ok((hits, ons))
}

/// Vertex `v` on face `f` of another operand, if it lies on the face.
fn touch(ops: &[Body], v: VertexRef, f: FaceRef, places: &Places) -> Result<Option<Touch>, Fail> {
    let (vb, fb) = (&ops[v.op], &ops[f.op]);
    let x = &vb.vertices[v.vertex];
    let surface = &fb.surfaces[fb.faces[f.face].surface];
    let off = surface.distance(x.point);
    if off > x.tolerance.get() + face_tolerance(fb, f.face) {
        return Ok(None);
    }
    let (u, w) = surface.project(x.point).param;
    let mine = vb
        .vertex(v.vertex)
        .and_then(|vx| vx.edge)
        .map(|e| face_of_edge(ops, EdgeRef { op: v.op, edge: e }))
        .unwrap_or(f);
    let place = places
        .place(f, Point2::new(u, w), 0.0)
        .map_err(|e| fail(e, mine, f))?;
    Ok((place != Place::Outside).then_some(Touch {
        vertex: v,
        face: f,
        place,
        off,
    }))
}

/// Where stretches cross faces of a third operand, inside them.
fn triple_points(
    ops: &[Body],
    pairs: &[Pair],
    faces: &[FaceRef],
    (tree, places): (&BoxTree, &Places),
    scope: Scope,
    m: &Meter,
) -> Result<Vec<Triple>, Fail> {
    let mut jobs: Vec<(usize, usize, FaceRef)> = Vec::new();
    for (pi, p) in pairs.iter().enumerate() {
        let FaceMeet::Meet { stretches, .. } = &p.meet else {
            continue;
        };
        for (k, s) in stretches.iter().enumerate() {
            let b = s.curve.bounds(s.range).grow(s.tolerance + SLACK);
            let probe = BoxTree::new(vec![(b, 0)]);
            for (_, j) in probe.pairs_with(tree) {
                let f = faces[j];
                let third = match scope {
                    Scope::Operands => f.op != p.a.op && f.op != p.b.op,
                    Scope::Pairs(_) => {
                        f != p.a && f != p.b && (scope.faces(p.a, f) || scope.faces(p.b, f))
                    }
                };
                if third {
                    jobs.push((pi, k, f));
                }
            }
        }
    }
    let found: Vec<Vec<Triple>> = m
        .par_map(&jobs, |m, &(pi, k, f)| {
            let p = &pairs[pi];
            let FaceMeet::Meet { stretches, .. } = &p.meet else {
                unreachable!()
            };
            let s = &stretches[k];
            let fb = &ops[f.op];
            let surface = &fb.surfaces[fb.faces[f.face].surface];
            let tol = s.tolerance.max(face_tolerance(fb, f.face));
            let hits = match curve_surface_in(&s.curve, s.range, surface, tol, m) {
                Ok(h) => h,
                // A stretch from a corner of the third face, touching its
                // surface there (#585): trimmed within the touch reach.
                Err(e) => corner_trimmed(fb, f.face, &s.curve, s.range, surface, tol, m)
                    .ok_or(e)
                    .map_err(|e| fail(e, p.a, f))?,
            };
            let mut out = Vec::new();
            for h in hits {
                let points = match h {
                    CurveHit::Point { point, .. } => vec![point],
                    CurveHit::On { t } => t.iter().map(|&t| s.curve.point(t)).collect(),
                };
                for point in points {
                    let (u, v) = surface.project(point).param;
                    let place = places
                        .place(f, Point2::new(u, v), 0.0)
                        .map_err(|e| fail(e, p.a, f))?;
                    if place != Place::Outside {
                        let of = |x: FaceRef| {
                            let b = &ops[x.op];
                            &b.surfaces[b.faces[x.face].surface]
                        };
                        let all = [of(p.a), of(p.b), surface];
                        let alone = super::corner::same_within(all, point).unwrap_or(0.0);
                        out.push(Triple {
                            pair: pi,
                            index: k,
                            point,
                            face: f,
                            alone,
                        });
                    }
                }
            }
            Ok(out)
        })
        // The first failure in order, not the first a thread found.
        .into_iter()
        .collect::<Result<_, _>>()?;
    Ok(found.into_iter().flatten().collect())
}

/// A stretch's hits on a third face's surface, where the search over its
/// whole range was uncertain and an end of it lies at a vertex of that
/// face (#585: a plane–plane stretch leaving a spline's corner in the
/// spline's tangent plane, a tangential double root the search can't
/// settle). The stretch within the touch reach of the vertex is a touch
/// by the touch rule, and the vertex a hit; the rest is searched, and a
/// hit it finds within that reach is the same touch. `None` when no end
/// lies at a vertex of the face, or the rest stays uncertain: the caller
/// keeps its refusal.
fn corner_trimmed(
    fb: &Body,
    face: FaceId,
    curve: &Curve,
    range: [f64; 2],
    surface: &crate::geom::Surface,
    tol: f64,
    m: &Meter,
) -> Option<Vec<CurveHit>> {
    use crate::intersect::Side;
    let mut corners = Vec::new();
    for l in fb.face_loops(face) {
        for fin in fb.loop_fins(l) {
            let e = &fb.edges[fb.fins[fin].edge];
            for v in [e.start, e.end] {
                if !corners.contains(&v) {
                    corners.push(v);
                }
            }
        }
    }
    let mut rest = range;
    let mut hits = Vec::new();
    // Each trimmed corner and its reach.
    let mut touched: Vec<(Point3, f64)> = Vec::new();
    for end in 0..2 {
        let t = range[end];
        let p = curve.point(t);
        let Some(&v) = corners.iter().find(|&&v| {
            let x = &fb.vertices[v];
            p.distance(x.point) <= x.tolerance.get().max(tol)
        }) else {
            continue;
        };
        let x = &fb.vertices[v];
        let reach = crate::tol::touch_reach(x.tolerance.get().max(tol));
        // The longest piece from the end, halving, whose box lies within
        // the reach of the vertex.
        let mut k = 0.5;
        let mut cut = None;
        for _ in 0..60 {
            let other = t + (range[1 - end] - t) * k;
            let piece = if end == 0 { [t, other] } else { [other, t] };
            let b = curve.piece_bounds(piece);
            let (lo, hi) = (b.min(), b.max());
            let far = |a: f64, l: f64, h: f64| (a - l).abs().max((h - a).abs());
            let (dx, dy, dz) = (
                far(x.point.x, lo.x, hi.x),
                far(x.point.y, lo.y, hi.y),
                far(x.point.z, lo.z, hi.z),
            );
            if crate::math::sqrt(dx * dx + dy * dy + dz * dz) <= reach {
                cut = Some(other);
                break;
            }
            k *= 0.5;
        }
        rest[end] = cut?;
        touched.push((x.point, reach));
        hits.push(CurveHit::Point {
            t,
            point: x.point,
            before: Side::Beyond,
            after: Side::Beyond,
        });
    }
    if hits.is_empty() {
        return None;
    }
    if rest[1] > rest[0] {
        let found = curve_surface_in(curve, rest, surface, tol, m).ok()?;
        hits.extend(found.into_iter().filter(|h| match h {
            CurveHit::Point { point, .. } => !touched.iter().any(|(c, r)| point.distance(*c) <= *r),
            CurveHit::On { .. } => true,
        }));
    }
    Some(hits)
}

/// Where stretches of one pair cross each other, found in the first
/// face's parameter plane by certified plane-curve crossings at every
/// shift by its surface's periods.
fn crossings_of(ops: &[Body], pairs: &[Pair]) -> Result<Vec<Cross>, Fail> {
    use crate::geom::intersect2::{Meet2, crossings};
    use crate::intersect::{shifted, shifts};
    let mut out = Vec::new();
    for (pi, p) in pairs.iter().enumerate() {
        let FaceMeet::Meet { stretches, .. } = &p.meet else {
            continue;
        };
        if stretches.len() < 2 {
            continue;
        }
        let b = &ops[p.a.op];
        let surface = &b.surfaces[b.faces[p.a.face].surface];
        let (pu, pv) = surface.periods();
        for i in 0..stretches.len() {
            for j in i + 1..stretches.len() {
                let (x, y) = (&stretches[i], &stretches[j]);
                let tol = x.tolerance.max(y.tolerance);
                let reach = x.curve.bounds(x.range).grow(tol);
                if !reach.intersects(&y.curve.bounds(y.range).grow(tol)) {
                    continue;
                }
                let (cx, mx) = &x.pcurves[0];
                let (cy, my) = &y.pcurves[0];
                let rx = x.range.map(|t| mx[0] + mx[1] * t);
                let ry = y.range.map(|t| my[0] + my[1] * t);
                for shift in shifts(cx, rx, cy, ry, [pu, pv]) {
                    let moved = shifted(cy, shift).ok_or(Fail::Uncertain(p.a, p.b))?;
                    let found =
                        crossings((cx, rx), (&moved, ry), tol).ok_or(Fail::Uncertain(p.a, p.b))?;
                    for m in found {
                        let Meet2::Point { ta, .. } = m else {
                            continue;
                        };
                        let t = (ta - mx[0]) / mx[1];
                        out.push(Cross {
                            pair: pi,
                            stretches: [i, j],
                            point: x.curve.point(t),
                            tolerance: tol,
                        });
                    }
                }
            }
        }
    }
    Ok(out)
}

/// Every point to cluster, with its position and radius.
fn candidates(
    ops: &[Body],
    pairs: &[Pair],
    hits: &[Hit],
    triples: &[Triple],
    crosses: &[Cross],
) -> (Vec<Cand>, Vec<(Point3, f64)>, Vec<f64>) {
    let mut cands = Vec::new();
    let mut points = Vec::new();
    // How far a candidate reaches to join a cluster, where that is more
    // than its radius: a touch at a corner of both faces.
    let mut joins: Vec<(usize, f64)> = Vec::new();
    for (op, b) in ops.iter().enumerate() {
        for v in b.vertices() {
            let x = &b.vertices[v];
            cands.push(Cand::Vertex(VertexRef { op, vertex: v }));
            points.push((x.point, x.tolerance.get()));
        }
    }
    for (i, h) in hits.iter().enumerate() {
        cands.push(Cand::Hit(i));
        points.push((h.point, h.radius));
    }
    for (pi, p) in pairs.iter().enumerate() {
        let tol_a = face_tolerance(&ops[p.a.op], p.a.face);
        let tol_b = face_tolerance(&ops[p.b.op], p.b.face);
        match &p.meet {
            FaceMeet::Meet {
                stretches,
                contacts,
                ..
            } => {
                for (k, s) in stretches.iter().enumerate() {
                    let r = s.tolerance + SLACK;
                    if whole_period(&s.curve, s.range) {
                        cands.push(Cand::Closed { pair: pi, index: k });
                        points.push((s.curve.point(s.range[0]), r));
                    } else {
                        for end in 0..2 {
                            cands.push(Cand::End {
                                pair: pi,
                                index: k,
                                end,
                            });
                            // Where a tolerant edge cut it, an end is known
                            // only to within its distance from the edge's hit.
                            points.push((s.curve.point(s.range[end]), r.max(s.ends[end] + SLACK)));
                        }
                    }
                }
                for (k, c) in contacts.iter().enumerate() {
                    // A touch on an edge of both faces, at a corner of
                    // each, may be a sliver the faces' box overlap clipped
                    // off a curve, which `surface_surface` gives as its
                    // middle (`ss::sliver`: within ten tolerances of it).
                    // It joins what lies that far, as a sliver stretch
                    // taken for a point does (#276), but the vertex grows
                    // only to cover the point itself. Issue #478: a copy's
                    // side leaving a box's bottom at 12° from a corner on
                    // its edge stayed in a few-nanometre overlap for 75
                    // nm, and its middle, 38 nm off, was a vertex alone.
                    let tol = tol_a.max(tol_b);
                    if c.reach == 0.0 && c.places.iter().all(|p| matches!(p, Place::OnEdge(_))) {
                        joins.push((cands.len(), 10.0 * (tol + SLACK)));
                    }
                    cands.push(Cand::Contact { pair: pi, index: k });
                    points.push((c.point, tol.max(c.reach)));
                }
            }
            FaceMeet::Coincident { rims, .. } => {
                for (k, r) in rims.iter().enumerate() {
                    let of = if r.of == 0 { p.a } else { p.b };
                    let b = &ops[of.op];
                    let x = &b.edges[r.edge];
                    let curve = &b.curves[x.curve];
                    for end in 0..2 {
                        cands.push(Cand::Rim {
                            pair: pi,
                            rim: k,
                            end,
                        });
                        // An end is known to its vertex's or its crossing
                        // edge's tolerance, not the faces' widest: a 30 µm
                        // vertex elsewhere on a face joined three rim ends
                        // 12 µm apart at a spline's corner into one vertex
                        // two fans of pieces met at (#585).
                        points.push((
                            curve.point(r.range[end]),
                            x.tolerance.get().max(r.ends[end]),
                        ));
                    }
                }
            }
        }
    }
    for (i, t) in triples.iter().enumerate() {
        cands.push(Cand::Triple(i));
        let p = &pairs[t.pair];
        let FaceMeet::Meet { stretches, .. } = &p.meet else {
            unreachable!()
        };
        points.push((t.point, stretches[t.index].tolerance + SLACK));
    }
    for (i, c) in crosses.iter().enumerate() {
        cands.push(Cand::Cross(i));
        points.push((c.point, c.tolerance + SLACK));
    }
    let mut reach: Vec<f64> = points.iter().map(|x| x.1).collect();
    for (i, r) in joins {
        reach[i] = reach[i].max(r);
    }
    (cands, points, reach)
}

/// Pairs of candidates proved to be one point of three faces.
///
/// Where three faces of three operands meet, each two of them have a
/// stretch and the third crosses it, so the point is found three times.
/// Each crossing lies within a stretch's tolerance of all three surfaces,
/// but where two of them are nearly tangent the three lie further apart
/// than that (60 nm, a torus and a ball 0.08 rad apart cutting a ball,
/// #2760), and as three vertices they leave the faces' arcs unjoined:
/// pieces that should part there run on into each other, and one was lost.
fn same_triples(cands: &[Cand], pairs: &[Pair], triples: &[Triple]) -> Vec<(usize, usize)> {
    let mut of: BTreeMap<[FaceRef; 3], Vec<(usize, &Triple)>> = BTreeMap::new();
    for (i, c) in cands.iter().enumerate() {
        if let Cand::Triple(t) = *c {
            let t = &triples[t];
            let mut faces = [pairs[t.pair].a, pairs[t.pair].b, t.face];
            faces.sort_unstable();
            of.entry(faces).or_default().push((i, t));
        }
    }
    let mut same = Vec::new();
    for found in of.values() {
        for (k, (i, a)) in found.iter().enumerate() {
            for (j, b) in &found[k + 1..] {
                // By the proof for whichever lies further off the surfaces.
                if a.point.distance(b.point) < a.alone.min(b.alone) {
                    same.push((*i, *j));
                }
            }
        }
    }
    same
}

/// Each candidate's cluster, as the index of its cluster's first member.
/// Two candidates are one when closer than the sum of their reaches (each
/// at least its radius) or where `same` lists them ([`same_triples`]); two
/// operand vertices `apart` says are distinct never are.
fn clusters(
    cands: &[Cand],
    points: &[(Point3, f64)],
    reach: &[f64],
    same: &[(usize, usize)],
    apart: impl Fn(VertexRef, VertexRef) -> bool,
) -> Vec<usize> {
    let n = cands.len();
    let mut parent: Vec<usize> = (0..n).collect();
    let mut ops: Vec<Vec<VertexRef>> = cands
        .iter()
        .map(|c| match c {
            Cand::Vertex(v) => vec![*v],
            _ => Vec::new(),
        })
        .collect();
    fn find(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    let boxes: Vec<(Box3, usize)> = points
        .iter()
        .enumerate()
        .map(|(i, &(p, _))| (Box3::from_point(p).grow(reach[i] + SLACK), i))
        .collect();
    let near = BoxTree::new(boxes)
        .self_pairs()
        .into_iter()
        .filter(|&(i, j)| points[i].0.distance(points[j].0) <= reach[i] + reach[j] + SLACK);
    for (i, j) in near.chain(same.iter().copied()) {
        let (a, b) = (find(&mut parent, i), find(&mut parent, j));
        if a == b || ops[a].iter().any(|&x| ops[b].iter().any(|&y| apart(x, y))) {
            continue;
        }
        let (lo, hi) = (a.min(b), a.max(b));
        parent[hi] = lo;
        let moved = std::mem::take(&mut ops[hi]);
        ops[lo].extend(moved);
    }
    (0..n).map(|i| find(&mut parent, i)).collect()
}

/// Two global vertices within resolution of each other along a carrier
/// (its points sorted) would make a piece shorter than any edge, which no
/// operand has: a tolerant vertex projecting within its tolerance onto an
/// edge of its own body where that edge ends at another vertex of the
/// body 0.3 µm away (#417's f186), or a stretch of two faces ending at
/// two vertices of one operand 10 µm apart across the face (#417's a950),
/// which clustering never merges. Both darts at the vertex then leave one
/// way, and splitting ties. The one nearer the carrier stays on it, ties
/// to the lower; the other keeps its own edges. Exact bodies never put two
/// vertices of a carrier within resolution of each other.
fn drop_coincident(points: &mut Vec<(f64, GvId)>, curve: &Curve, gvs: &[Gv]) {
    let mut k = 0;
    while k + 1 < points.len() {
        let ((t0, g0), (t1, g1)) = (points[k], points[k + 1]);
        if g0 != g1 && curve.point(t0).distance(curve.point(t1)) <= LINEAR_RESOLUTION {
            let off = |g: GvId| curve.point(t0).distance(gvs[g].point);
            let drop = if (off(g0), g0) <= (off(g1), g1) {
                k + 1
            } else {
                k
            };
            points.remove(drop);
        } else {
            k += 1;
        }
    }
}

/// Whether `range` is a whole period of a periodic curve.
fn whole_period(c: &Curve, [r0, r1]: [f64; 2]) -> bool {
    c.period().is_some_and(|p| (r1 - r0 - p).abs() <= 1e-12 * p)
}

/// The parameter of `p` on a carrier, within its range, if it lies on it.
fn param_on(c: &Carrier, p: Point3, reach: f64) -> Option<f64> {
    let [r0, r1] = c.range;
    let foot = c.curve.project(p);
    let mut t = foot.param;
    if let Some(per) = c.curve.period() {
        t = r0 + (t - r0).rem_euclid(per);
    }
    let slack = 1e-12 * (r1 - r0).abs().max(1.0);
    if foot.distance <= reach && t >= r0 - slack && t <= r1 + slack {
        return Some(t.clamp(r0, r1));
    }
    // Near an end, the projection may land just past it.
    [r0, r1]
        .into_iter()
        .find(|&end| c.curve.point(end).distance(p) <= reach)
}

/// Adds global vertex `g` at `p` to a carrier, at its projection.
fn add_point(c: &mut Carrier, p: Point3, g: GvId, gvs: &[Gv]) {
    if let Some(t) = new_point(c, p, g, gvs) {
        c.points.push((t, g));
    }
}

/// Where on a carrier the global vertex `g`, at `p`, lies, if it does and
/// isn't there yet.
fn new_point(c: &Carrier, p: Point3, g: GvId, gvs: &[Gv]) -> Option<f64> {
    if c.points.iter().any(|x| x.1 == g) {
        return None;
    }
    // A global vertex lies on a carrier within the vertex's own tolerance
    // too: one on a tolerant edge reaches an exact stretch beside it
    // (design 299).
    let reach = (c.tolerance.max(LINEAR_RESOLUTION) * 4.0 + SLACK).max(gvs[g].tolerance + SLACK);
    param_on(c, p, reach)
}

/// Whether a cut placed on an edge of a face is a curve of its own there: no
/// operand's edge runs with it, and it joins two vertices of the face's
/// boundary that no one piece of the boundary does. (One that ends elsewhere
/// runs past the face, off its corner.) Another cut goes on from each end:
/// where the sliver's other two are touches, this one alone closes nothing.
/// Where a box's lid stands 40 to 80 nm out of a cylinder, the cut across its
/// end wall leaves the lid's corner, microns long and with its middle within
/// tolerance of the lid's edge; taken for that edge, it cut the wall nowhere
/// (#2592).
fn runs_apart(table: &Table, f: FaceRef, g: GeId) -> bool {
    let e = &table.edges[g];
    let own = |h: &Ge| h.members.iter().any(|m| matches!(m, Member::Edge(_)));
    let ends = |h: &Ge| [h.start.min(h.end), h.start.max(h.end)];
    let boundary = table.faces[&f].loops.iter().flat_map(|l| match l {
        Boundary::Arcs(a) => &a[..],
        Boundary::Lone(_) => &[],
    });
    let on: Vec<_> = boundary.map(|a| ends(&table.edges[a.0])).collect();
    let goes_on = |v: GvId| {
        let mut cuts = table.edges.iter().enumerate();
        cuts.any(|(h, x)| h != g && !own(x) && [x.start, x.end].contains(&v))
    };
    let met = |v: GvId| on.iter().any(|h| h.contains(&v)) && goes_on(v);
    !own(e) && e.start != e.end && met(e.start) && met(e.end) && !on.contains(&ends(e))
}

/// The operands any of whose meetings with another holds a stretch `any`
/// takes: the tools, or the one body whose own faces are met.
fn operands_with(
    pairs: &[Pair],
    any: impl Fn(&crate::intersect::Stretch) -> bool,
) -> BTreeSet<usize> {
    pairs
        .iter()
        .filter(|p| match &p.meet {
            FaceMeet::Meet { stretches, .. } => stretches.iter().any(&any),
            FaceMeet::Coincident { .. } => false,
        })
        .flat_map(|p| [p.a.op, p.b.op].map(|op| (op, p.a.op == p.b.op)))
        .filter(|&(op, own)| op > 0 || own)
        .map(|(op, _)| op)
        .collect()
}

/// Stretches on one face that run along one curve: two coincident faces
/// of other operands both crossing it.
fn stretches_together(
    pairs: &[Pair],
    stretch_carrier: &BTreeMap<(usize, usize), usize>,
    carriers: &[Carrier],
) -> Vec<(usize, usize)> {
    let mut by_face: BTreeMap<FaceRef, Vec<usize>> = BTreeMap::new();
    for (pi, p) in pairs.iter().enumerate() {
        if let FaceMeet::Meet { stretches, .. } = &p.meet {
            for k in 0..stretches.len() {
                let c = stretch_carrier[&(pi, k)];
                by_face.entry(p.a).or_default().push(c);
                by_face.entry(p.b).or_default().push(c);
            }
        }
    }
    let mut out = Vec::new();
    for list in by_face.values() {
        // Each carrier's bounds once, and only the pairs whose grown
        // boxes meet: the race's block top holds a stretch per pin, and
        // every pair of its 1,000 recomputed both curves' bounds (#254).
        let boxes: Vec<(Box3, f64)> = list
            .iter()
            .map(|&c| {
                (
                    carriers[c].curve.bounds(carriers[c].range),
                    carriers[c].tolerance,
                )
            })
            .collect();
        for (i, j) in close_pairs(&boxes) {
            let (x, y) = (list[i], list[j]);
            if together(&carriers[x], &carriers[y]) {
                out.push((x.min(y), x.max(y)));
            }
        }
    }
    out
}

/// The pairs of positions `(i, j)`, `i < j`, in that order, whose boxes
/// [`together_within`] wouldn't part at once: `boxes[i].0` and
/// `boxes[j].0`, each grown by `boxes[i].1 + boxes[j].1 + SLACK`, meet.
/// A sweep along x stops at the first box past the largest reach any
/// partner could have, both grown by it (with a little more for the
/// rounding of the grown sides).
fn close_pairs(boxes: &[(Box3, f64)]) -> Vec<(usize, usize)> {
    let tmax = boxes.iter().map(|b| b.1).fold(0.0f64, f64::max);
    let mut order: Vec<usize> = (0..boxes.len()).collect();
    order.sort_by(|&a, &b| {
        boxes[a]
            .0
            .min()
            .x
            .total_cmp(&boxes[b].0.min().x)
            .then(a.cmp(&b))
    });
    let mut out = Vec::new();
    for (k, &i) in order.iter().enumerate() {
        let (bi, ti) = boxes[i];
        let edge = bi.max().x;
        let far = 2.0 * (ti + tmax + SLACK) * (1.0 + 1e-9) + 1e-12 * (1.0 + edge.abs());
        for &j in &order[k + 1..] {
            let (bj, tj) = boxes[j];
            if bj.min().x > edge + far {
                break;
            }
            let r = ti + tj + SLACK;
            if bi.grow(r).intersects(&bj.grow(r)) {
                out.push((i.min(j), i.max(j)));
            }
        }
    }
    out.sort_unstable();
    out
}

/// An operand's edge lying in another operand's face and a stretch on
/// that face that run along each other: within the reach the edge was
/// found lying in the face at, the face's boundary tolerance. A tool's
/// edge a micron above a tolerant face, inside its tube, and the stretch
/// where the tool's side meets the face are one edge, and the strip of
/// the tool's side between them is no strip (design 299's slivers).
fn ons_together(
    ops: &[Body],
    pairs: &[Pair],
    ons: &[OnHit],
    edge_carrier: &BTreeMap<EdgeRef, usize>,
    stretch_carrier: &BTreeMap<(usize, usize), usize>,
    carriers: &[Carrier],
) -> BTreeMap<(usize, usize), f64> {
    let mut out = BTreeMap::new();
    for o in ons {
        let x = edge_carrier[&o.edge];
        let fb = &ops[o.face.op];
        let reach = carriers[x].tolerance.max(face_tolerance(fb, o.face.face));
        for (pi, p) in pairs.iter().enumerate() {
            if p.a != o.face && p.b != o.face {
                continue;
            }
            if let FaceMeet::Meet { stretches, .. } = &p.meet {
                for k in 0..stretches.len() {
                    let y = stretch_carrier[&(pi, k)];
                    let r = reach + carriers[y].tolerance;
                    if together_within(&carriers[x], &carriers[y], r) {
                        let w = out.entry((x.min(y), x.max(y))).or_insert(r);
                        *w = w.max(r);
                    }
                }
            }
        }
    }
    out
}

/// Whether two carriers run along each other: three points of the
/// shorter within both tolerances of the other.
fn together(a: &Carrier, b: &Carrier) -> bool {
    together_within(a, b, a.tolerance + b.tolerance)
}

/// Whether two carriers run along each other: three points of either
/// within `reach` of the other.
fn together_within(a: &Carrier, b: &Carrier, reach: f64) -> bool {
    let reach = reach + SLACK;
    let ba = a.curve.bounds(a.range).grow(reach);
    let bb = b.curve.bounds(b.range).grow(reach);
    if !ba.intersects(&bb) {
        return false;
    }
    [0.25, 0.5, 0.75].iter().all(|&f| {
        let p = a.curve.point(a.range[0] + (a.range[1] - a.range[0]) * f);
        param_on(b, p, reach).is_some()
    }) || [0.25, 0.5, 0.75].iter().all(|&f| {
        let p = b.curve.point(b.range[0] + (b.range[1] - b.range[0]) * f);
        param_on(a, p, reach).is_some()
    }) || overlapping(a, b, reach)
}

/// Whether two carriers run along each other over part of each (#652,
/// FTC 10: a plane crossed where two faces tangent along a line meet it,
/// their stretches overlapping end over end): an end of each lies on the
/// other, those ends lie apart, and the middle between them lies on both.
/// Carriers only meeting end to end don't.
fn overlapping(a: &Carrier, b: &Carrier, reach: f64) -> bool {
    let ends = |c: &Carrier| [c.range[0], c.range[1]].map(|t| (t, c.curve.point(t)));
    for (ta, pa) in ends(a) {
        if param_on(b, pa, reach).is_none() {
            continue;
        }
        for (_, pb) in ends(b) {
            let Some(sa) = param_on(a, pb, reach) else {
                continue;
            };
            if pa.distance(pb) <= 4.0 * reach {
                continue;
            }
            let mid = a.curve.point(0.5 * (ta + sa));
            if param_on(b, mid, reach).is_some() {
                return true;
            }
        }
    }
    false
}

/// The faces a carrier lies on: its edge's, or the two it is a stretch of.
fn carried_by(ops: &[Body], pairs: &[Pair], member: Member) -> Vec<FaceRef> {
    match member {
        Member::Edge(e) => edge_faces(&ops[e.op], e.edge)
            .into_iter()
            .map(|face| FaceRef { op: e.op, face })
            .collect(),
        Member::Stretch { pair, .. } => vec![pairs[pair].a, pairs[pair].b],
    }
}

/// The middles of a carrier's ways round from one of its vertices back to
/// it that don't close: the curve's two ends are two points the vertex
/// took in, as where a pin's side leaves a cone's hole by a few
/// nanometres of its rim and comes back a few micrometres on (#2939). No
/// edge runs from a vertex to itself but round a closed curve, so such a
/// way is two edges, with a vertex halfway.
fn open_loops(c: &Carrier, gvs: &[Gv]) -> Vec<(f64, Point3)> {
    if c.closed || c.points.len() < 2 {
        return Vec::new();
    }
    let mut points = c.points.clone();
    points.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
    let reach = c.tolerance.max(LINEAR_RESOLUTION) * 4.0 + SLACK;
    points
        .windows(2)
        .filter(|w| w[0].1 == w[1].1 && !super::merge::goes_round(&c.curve, [w[0].0, w[1].0]))
        .filter_map(|w| {
            let t = 0.5 * (w[0].0 + w[1].0);
            let mid = c.curve.point(t);
            let within = reach.max(gvs[w[0].1].tolerance + SLACK);
            let far = |u: f64| mid.distance(c.curve.point(u)) > within;
            (far(w[0].0) && far(w[1].0)).then_some((t, mid))
        })
        .collect()
}

/// Shares vertices between related carriers until nothing changes.
fn share_points(carriers: &mut [Carrier], related: &[(usize, usize)], gvs: &[Gv]) {
    for _ in 0..8 {
        let mut changed = false;
        for &(x, y) in related {
            for (from, to) in [(x, y), (y, x)] {
                let pts: Vec<GvId> = carriers[from].points.iter().map(|p| p.1).collect();
                for g in pts {
                    if carriers[to].points.iter().any(|p| p.1 == g) {
                        continue;
                    }
                    let before = carriers[to].points.len();
                    add_point(&mut carriers[to], gvs[g].point, g, gvs);
                    changed |= carriers[to].points.len() > before;
                }
            }
        }
        if !changed {
            break;
        }
    }
}

/// Each piece's global edge: pieces of related carriers between the same
/// two vertices whose middles lie on each other are one. So are pieces of
/// carriers not known to run together whose two vertices clustering grew
/// past the carriers' tolerances (a touch's reach took in two operands'
/// corners) and which lie within those vertices' tolerances of each other
/// all along: two edges a few resolutions apart between one pair of
/// vertices, which no ordering of their darts could part (#558). The
/// second map gives each such edge the gap its tolerance must cover.
fn identify(
    pieces: &[Piece],
    carriers: &[Carrier],
    related: &[(usize, usize)],
    wide: &BTreeMap<(usize, usize), f64>,
    gvs: &[Gv],
) -> (Vec<GeId>, BTreeMap<GeId, f64>) {
    let mut parent: Vec<usize> = (0..carriers.len()).collect();
    fn find(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    for &(x, y) in related {
        let (a, b) = (find(&mut parent, x), find(&mut parent, y));
        if a != b {
            parent[a.max(b)] = a.min(b);
        }
    }
    let mut groups: BTreeMap<(usize, GvId, GvId), Vec<usize>> = BTreeMap::new();
    for (i, p) in pieces.iter().enumerate() {
        let class = find(&mut parent, p.carrier);
        let key = (class, p.start.min(p.end), p.start.max(p.end));
        groups.entry(key).or_default().push(i);
    }
    let mut by_ends: BTreeMap<(GvId, GvId), Vec<usize>> = BTreeMap::new();
    for (i, p) in pieces.iter().enumerate() {
        if p.start != p.end {
            by_ends
                .entry((p.start.min(p.end), p.start.max(p.end)))
                .or_default()
                .push(i);
        }
    }
    let mut gaps: BTreeMap<GeId, f64> = BTreeMap::new();
    let mut out = vec![usize::MAX; pieces.len()];
    let mut next = 0;
    // Number global edges in piece order, so they follow the carriers.
    let mut order: Vec<usize> = (0..pieces.len()).collect();
    order.sort_unstable();
    let mut key_of = vec![(0, 0, 0); pieces.len()];
    for (k, list) in &groups {
        for &i in list {
            key_of[i] = *k;
        }
    }
    for i in order {
        if out[i] != usize::MAX {
            continue;
        }
        out[i] = next;
        let mid = middle(&pieces[i], carriers);
        for &j in &groups[&key_of[i]] {
            if out[j] != usize::MAX {
                continue;
            }
            let c = &carriers[pieces[j].carrier];
            let ci = &carriers[pieces[i].carrier];
            let mut reach = c.tolerance + ci.tolerance + SLACK;
            // An edge lying in a tolerant face and a stretch on it run
            // together as far as the face's tube (see `ons_together`).
            let (x, y) = (pieces[i].carrier, pieces[j].carrier);
            if let Some(&w) = wide.get(&(x.min(y), x.max(y))) {
                reach = reach.max(w / 4.0);
            }
            // Each middle on the other piece: two curves' parameters
            // needn't agree (a traced stretch along a lofted rim), so
            // their middles needn't either; two arcs of one curve between
            // the same vertices still differ, the other's middle off the
            // piece.
            let mid_j = middle(&pieces[j], carriers);
            let on = |p: &Piece, c: &Carrier, x: Point3| {
                param_on(c, x, reach * 4.0).is_some_and(|t| {
                    inside_range(
                        &Piece {
                            range: [t, t],
                            ..*p
                        },
                        p.range,
                        c,
                    )
                })
            };
            if c.curve.distance(mid) <= reach * 4.0
                && (mid_j.distance(mid) <= reach * 4.0 + 1e-6 * piece_length(&pieces[i], carriers)
                    || (on(&pieces[j], c, mid) && on(&pieces[i], ci, mid_j)))
            {
                out[j] = next;
            }
        }
        let p = &pieces[i];
        if p.start != p.end {
            let ci = &carriers[p.carrier];
            let grown = gvs[p.start].tolerance.max(gvs[p.end].tolerance);
            for &j in &by_ends[&(p.start.min(p.end), p.start.max(p.end))] {
                let c = &carriers[pieces[j].carrier];
                if out[j] != usize::MAX
                    || key_of[j].0 == key_of[i].0
                    || grown <= ci.tolerance + c.tolerance + SLACK
                {
                    continue;
                }
                if let Some(gap) = alongside(&pieces[i], ci, &pieces[j], c, grown) {
                    out[j] = next;
                    let g = gaps.entry(next).or_insert(0.0);
                    *g = g.max(gap);
                }
            }
        }
        next += 1;
    }
    (out, gaps)
}

/// How far apart two pieces between the same two vertices lie, when each
/// lies within `reach` of the other at its quarter points and middle,
/// inside the other's range: else `None`.
fn alongside(a: &Piece, ca: &Carrier, b: &Piece, cb: &Carrier, reach: f64) -> Option<f64> {
    let reach = reach + SLACK;
    let mut gap: f64 = 0.0;
    for (p, cp, q, cq) in [(a, ca, b, cb), (b, cb, a, ca)] {
        for f in [0.25, 0.5, 0.75] {
            let x = cp.curve.point(p.range[0] + (p.range[1] - p.range[0]) * f);
            let t = param_on(cq, x, reach)?;
            let inside = Piece {
                range: [t, t],
                ..*q
            };
            if !inside_range(&inside, q.range, cq) {
                return None;
            }
            gap = gap.max(cq.curve.point(t).distance(x));
        }
    }
    Some(gap)
}

fn middle(p: &Piece, carriers: &[Carrier]) -> Point3 {
    carriers[p.carrier]
        .curve
        .point((p.range[0] + p.range[1]) / 2.0)
}

fn piece_length(p: &Piece, carriers: &[Carrier]) -> f64 {
    let c = &carriers[p.carrier].curve;
    let n = 8;
    (0..n)
        .map(|k| {
            let at =
                |k: usize| c.point(p.range[0] + (p.range[1] - p.range[0]) * k as f64 / n as f64);
            at(k).distance(at(k + 1))
        })
        .sum()
}

/// Whether a piece lies inside `range` of its carrier (by its middle).
fn inside_range(p: &Piece, [r0, r1]: [f64; 2], c: &Carrier) -> bool {
    let mid = (p.range[0] + p.range[1]) / 2.0;
    let mid = match (c.curve.period(), c.closed) {
        (Some(per), _) => r0 + (mid - r0).rem_euclid(per),
        _ => mid,
    };
    r0 <= mid && mid <= r1
}

/// A face's loops as global edges.
#[allow(clippy::too_many_arguments)]
fn boundary(
    ops: &[Body],
    f: FaceRef,
    carriers: &[Carrier],
    carrier_pieces: &[Vec<usize>],
    edge_carrier: &BTreeMap<EdgeRef, usize>,
    pieces: &[Piece],
    piece_ge: &[GeId],
    ges: &[Ge],
    vertex_gv: &BTreeMap<VertexRef, GvId>,
) -> FaceWork {
    let b = &ops[f.op];
    let mut work = FaceWork::default();
    for l in b.face_loops(f.face) {
        if let Some(v) = b.loops[l].vertex {
            work.loops.push(Boundary::Lone(
                vertex_gv[&VertexRef {
                    op: f.op,
                    vertex: v,
                }],
            ));
            continue;
        }
        let mut arcs = Vec::new();
        for fin in b.loop_fins(l) {
            let fi = &b.fins[fin];
            let c = edge_carrier[&EdgeRef {
                op: f.op,
                edge: fi.edge,
            }];
            let mut run: Vec<(GeId, Sense)> = carrier_pieces[c]
                .iter()
                .map(|&q| {
                    let ge = piece_ge[q];
                    (ge, along(&ges[ge], &pieces[q], &carriers[c]))
                })
                .collect();
            if fi.sense == Sense::Reversed {
                run.reverse();
                for x in &mut run {
                    x.1 = x.1.flipped();
                }
            }
            arcs.extend(run);
        }
        work.loops.push(Boundary::Arcs(arcs));
    }
    work
}

/// Whether a carrier's piece runs the way of its global edge.
fn along(ge: &Ge, piece: &Piece, c: &Carrier) -> Sense {
    if ge.start != ge.end && piece.start != piece.end {
        return if ge.start == piece.start {
            Sense::Forward
        } else {
            Sense::Reversed
        };
    }
    // A closed piece: compare the curves' directions in the middle.
    let t = (piece.range[0] + piece.range[1]) / 2.0;
    let p = c.curve.point(t);
    let d = c.curve.eval(t).d1;
    let s = ge.curve.project(p).param;
    let e = ge.curve.eval(s).d1;
    if d.dot(e) >= 0.0 {
        Sense::Forward
    } else {
        Sense::Reversed
    }
}

/// Gives every global edge its pcurve on each face that uses it.
fn pcurves(ops: &[Body], pairs: &[Pair], table: &mut Table, m: &Meter) -> Result<(), Fail> {
    let mut uses: BTreeSet<(GeId, FaceRef)> = BTreeSet::new();
    for (&f, w) in &table.faces {
        for l in &w.loops {
            if let Boundary::Arcs(a) = l {
                for &(g, _) in a {
                    uses.insert((g, f));
                }
            }
        }
        for &g in &w.interior {
            uses.insert((g, f));
        }
    }
    let uses: Vec<(GeId, FaceRef)> = uses.into_iter().collect();
    let found: Vec<((Curve2, [f64; 2]), f64)> = m
        .par_map(&uses, |m, &(g, f)| {
            pcurve_of(ops, pairs, &table.edges[g], f, m)
        })
        // The first failure in order, not the first a thread found.
        .into_iter()
        .collect::<Result<_, _>>()?;
    for ((g, f), (pc, tol)) in uses.into_iter().zip(found) {
        let ge = &mut table.edges[g];
        ge.tolerance = ge.tolerance.max(tol);
        ge.pcurves.insert(f, pc);
    }
    Ok(())
}

/// A global edge's pcurve on face `f`, and the tolerance it needs: its
/// own fin's where its curve is the face's own edge's, its stretch's where
/// it is a stretch of the face, otherwise exact or fitted.
fn pcurve_of(
    ops: &[Body],
    pairs: &[Pair],
    ge: &Ge,
    f: FaceRef,
    m: &Meter,
) -> Result<((Curve2, [f64; 2]), f64), Fail> {
    let b = &ops[f.op];
    match ge.members[0] {
        Member::Edge(e) if e.op == f.op => {
            let fin = b
                .edge_fins(e.edge)
                .find(|&x| b.loops[b.fins[x].loop_].face == f.face);
            if let Some(pc) = fin.and_then(|x| b.fins[x].pcurve) {
                return Ok(((b.curves2[pc.curve].clone(), pc.map), ge.tolerance));
            }
        }
        Member::Stretch { pair, index } => {
            let p = &pairs[pair];
            if let FaceMeet::Meet { stretches, .. } = &p.meet {
                let s = &stretches[index];
                let own = if p.a == f {
                    Some(&s.pcurves[0])
                } else if p.b == f {
                    Some(&s.pcurves[1])
                } else {
                    None
                };
                // A piece of a closed stretch past the end of its period
                // leaves a fitted pcurve's domain: fitted again below.
                if let Some((c2, map)) = own {
                    let [d0, d1] = c2.domain();
                    let [p0, p1] = ge.interval.map(|t| map[0] + map[1] * t);
                    let slack = 1e-12 * (d1 - d0).abs().max(1.0);
                    if p0.min(p1) >= d0 - slack && p0.max(p1) <= d1 + slack {
                        return Ok(((c2.clone(), *map), ge.tolerance));
                    }
                }
            }
        }
        Member::Edge(_) => {}
    }
    let surface = &b.surfaces[b.faces[f.face].surface];
    if let Some(found) = crate::pcurve::exact(surface, &ge.curve, ge.interval, ge.tolerance) {
        return Ok((found, ge.tolerance));
    }
    let other = match ge.members[0] {
        Member::Edge(e) => face_of_edge(ops, e),
        Member::Stretch { pair, .. } => pairs[pair].a,
    };
    // A straight edge near a plane: its projection, the edge's tolerance
    // grown to how far it lies off (#804).
    if let Some((found, gap)) = crate::pcurve::line_near_plane(surface, &ge.curve, ge.interval) {
        return Ok((found, ge.tolerance.max(gap * 1.0001 + 1e-12)));
    }
    // A tolerant edge lies measurably off another operand's coincident
    // face: fitted as healing and merging fit one (design 299).
    let (n, bound) = crate::intersect::fit_pcurve(surface, &ge.curve, ge.interval, m)
        .or_else(|_| {
            crate::intersect::fit_pcurve_tolerant(surface, &ge.curve, ge.interval, ge.tolerance, m)
        })
        .map_err(|e| fail(e, other, f))?;
    Ok((
        (Curve2::Nurbs2(Arc::new(n)), [0.0, 1.0]),
        ge.tolerance.max(bound),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{Rigid, Surface, Vector3};
    use crate::name::OpKey;
    use crate::primitive;

    /// Stretches along one line overlapping end over end run together
    /// (#652, FTC 10's plane crossed where two faces tangent along a line
    /// meet it): neither holds three points of the other, yet left
    /// unrelated their pieces lie on each other and the face's split
    /// can't order them. Stretches only meeting end to end, or apart,
    /// don't.
    #[test]
    fn stretches_overlapping_end_over_end_run_together() {
        use crate::geom::{Line, Point3};
        let carrier = |x0: f64, x1: f64| Carrier {
            member: Member::Stretch { pair: 0, index: 0 },
            curve: Curve::Line(
                Line::new(Point3::new(0.0, 0.023, 0.0375), Vector3::new(1.0, 0.0, 0.0)).unwrap(),
            ),
            range: [x0, x1],
            closed: false,
            tolerance: 1e-8,
            points: Vec::new(),
        };
        // Overlapping by half of each: a quarter point of each off the
        // other.
        let (a, b) = (carrier(0.0, 0.1), carrier(0.05, 0.15));
        assert!(together(&a, &b) && together(&b, &a));
        // End to end, or apart.
        let (c, d) = (carrier(0.0, 0.1), carrier(0.1, 0.2));
        assert!(!together(&c, &d) && !together(&d, &c));
        let e = carrier(0.1001, 0.2);
        assert!(!together(&c, &e));
        // One holding the other, as before.
        assert!(together(&carrier(0.0, 0.1), &carrier(0.02, 0.04)));
    }

    /// `close_pairs` finds exactly the pairs whose boxes, each grown by
    /// both tolerances and `SLACK`, meet, in the nested loop's order, as a
    /// brute force over every pair does (#254).
    #[test]
    fn close_pairs_are_every_pair_whose_grown_boxes_meet() {
        use crate::geom::{Box3, Point3};
        let mut s = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 11) as f64 / (1u64 << 53) as f64
        };
        for _ in 0..20 {
            let boxes: Vec<(Box3, f64)> = (0..300)
                .map(|_| {
                    let (x, y, z) = (40.0 * next(), 25.0 * next(), next());
                    let (w, h) = (0.7 * next(), 0.7 * next());
                    let t = [1e-8, 1e-7, 1e-3][(next() * 3.0) as usize % 3];
                    (
                        Box3::new(Point3::new(x, y, z), Point3::new(x + w, y + h, z)),
                        t,
                    )
                })
                .collect();
            let mut brute = Vec::new();
            for i in 0..boxes.len() {
                for j in i + 1..boxes.len() {
                    let r = boxes[i].1 + boxes[j].1 + SLACK;
                    if boxes[i].0.grow(r).intersects(&boxes[j].0.grow(r)) {
                        brute.push((i, j));
                    }
                }
            }
            assert_eq!(close_pairs(&boxes), brute);
        }
    }

    fn at(x: f64, y: f64, z: f64) -> Rigid {
        Rigid::translation(Vector3::new(x, y, z))
    }

    #[test]
    fn a_valid_bodys_faces_listed_with_each_other_split_nothing() {
        // In one body (a self-union) only listed pairs meet, and faces
        // meeting at the edges they share make nothing new.
        let b = primitive::block(OpKey(1), 1.0, 2.0, 3.0, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let faces: Vec<FaceId> = b.faces().collect();
        let mut pairs = BTreeSet::new();
        for (i, &x) in faces.iter().enumerate() {
            for &y in &faces[i + 1..] {
                pairs.insert((x.min(y), x.max(y)));
            }
        }
        let m = Meter::free(); // unmetered: a test
        let ops = [b.clone()];
        let t = build_in(&ops, Scope::Pairs(&pairs), &m).unwrap();
        assert!(t.one);
        assert_eq!(t.edges.len(), b.edges().count());
        assert_eq!(t.vertices.len(), b.vertices().count());
        for w in t.faces.values() {
            assert!(w.interior.is_empty() && w.nodes.is_empty());
        }
        sound(&ops, &t);
    }

    /// Checks that every loop of every face closes through its global
    /// edges, and that every pcurve fits its edge on its face.
    fn sound(ops: &[Body], t: &Table) {
        let ends = |g: GeId, s: Sense| {
            let e = &t.edges[g];
            match s {
                Sense::Forward => (e.start, e.end),
                Sense::Reversed => (e.end, e.start),
            }
        };
        for (f, w) in &t.faces {
            for l in &w.loops {
                if let Boundary::Arcs(a) = l {
                    for (k, &(g, s)) in a.iter().enumerate() {
                        let (g2, s2) = a[(k + 1) % a.len()];
                        assert_eq!(ends(g, s).1, ends(g2, s2).0, "{f:?} loop breaks");
                    }
                }
            }
            let b = &ops[f.op];
            let surface = &b.surfaces[b.faces[f.face].surface];
            let used = w
                .loops
                .iter()
                .flat_map(|l| match l {
                    Boundary::Arcs(a) => a.iter().map(|x| x.0).collect(),
                    Boundary::Lone(_) => Vec::new(),
                })
                .chain(w.interior.iter().copied());
            for g in used {
                let e = &t.edges[g];
                let (c2, map) = &e.pcurves[f];
                for k in 0..=8 {
                    let s = e.interval[0] + (e.interval[1] - e.interval[0]) * f64::from(k) / 8.0;
                    let q = c2.point(map[0] + map[1] * s);
                    let d = surface.point(q.x, q.y).distance(e.curve.point(s));
                    assert!(d <= e.tolerance * 1.01 + 1e-12, "{f:?} edge {g}: {d}");
                }
                for (end, gv) in [(e.interval[0], e.start), (e.interval[1], e.end)] {
                    let v = &t.vertices[gv];
                    let d = e.curve.point(end).distance(v.point);
                    assert!(
                        d <= v.tolerance.max(e.tolerance) * 4.0 + 1e-12,
                        "vertex {gv}: {d}"
                    );
                }
            }
        }
    }

    /// The face of `ops[op]` on a plane through `p` with normal along `n`,
    /// or the first face on a surface of that kind.
    fn plane_face(ops: &[Body], op: usize, p: Point3, n: Vector3) -> FaceRef {
        let b = &ops[op];
        let face = b
            .faces()
            .find(|&f| {
                let s = &b.surfaces[b.faces[f].surface];
                matches!(s, Surface::Plane(_))
                    && s.distance(p) < 1e-12
                    && s.frame().unwrap().z().get().cross(n).length() < 1e-12
            })
            .expect("a face on the plane");
        FaceRef { op, face }
    }

    fn cylinder_face(ops: &[Body], op: usize) -> FaceRef {
        let b = &ops[op];
        let face = b
            .faces()
            .find(|&f| matches!(b.surfaces[b.faces[f].surface], Surface::Cylinder(_)))
            .unwrap();
        FaceRef { op, face }
    }

    #[test]
    fn a_rod_through_a_plate() {
        let plate = primitive::block(OpKey(1), 4.0, 4.0, 1.0, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let rod = primitive::cylinder(OpKey(2), 0.5, 3.0, &at(2.0, 2.0, -1.0))
            .unwrap()
            .0;
        let ops = [plate, rod];
        let t = build(&ops, &crate::work::Meter::free()).unwrap(); // unmetered: a test
        sound(&ops, &t);
        // The plate's 8 corners, the rod's 2 circle vertices, and one
        // vertex on each circle where the rod passes the plate's faces.
        assert_eq!(t.vertices.len(), 12);
        assert_eq!(t.edges.len(), 12 + 2 + 2);
        let top = plane_face(
            &ops,
            0,
            Point3::new(0.0, 0.0, 1.0),
            Vector3::new(0.0, 0.0, 1.0),
        );
        let bottom = plane_face(&ops, 0, Point3::ORIGIN, Vector3::new(0.0, 0.0, 1.0));
        let side = cylinder_face(&ops, 1);
        assert_eq!(t.faces[&top].interior.len(), 1);
        assert_eq!(t.faces[&bottom].interior.len(), 1);
        assert_eq!(t.faces[&side].interior.len(), 2);
        let circle = &t.edges[t.faces[&top].interior[0]];
        assert_eq!(circle.start, circle.end);
        assert!(matches!(circle.curve, Curve::Circle(_)));
        assert!(t.coincident.is_empty());
    }

    #[test]
    fn crossing_ellipses_are_cut_where_they_cross() {
        // Equal cylinders crossing at right angles meet in two ellipses
        // that cross where the cylinders touch: each ellipse is cut there,
        // so each side face holds four arcs between two new vertices.
        let a = primitive::cylinder(OpKey(1), 1.0, 4.0, &at(0.0, 0.0, -2.0))
            .unwrap()
            .0;
        let across = Rigid::rotation(
            Vector3::new(1.0, 0.0, 0.0).normalize().unwrap(),
            core::f64::consts::FRAC_PI_2,
        );
        let b = a.transformed(&across).unwrap();
        let ops = [a, b];
        let t = build(&ops, &crate::work::Meter::free()).unwrap(); // unmetered: a test
        sound(&ops, &t);
        for op in 0..2 {
            let side = cylinder_face(&ops, op);
            let w = &t.faces[&side];
            assert_eq!(w.interior.len(), 4);
            let ends: BTreeSet<GvId> = w
                .interior
                .iter()
                .flat_map(|&g| [t.edges[g].start, t.edges[g].end])
                .collect();
            assert_eq!(ends.len(), 2);
        }
    }

    /// Two crossing blocks, and A's +x face and B's +y face, which cross.
    fn glue_blocks() -> ([Body; 2], (FaceId, FaceId)) {
        let a = primitive::block(OpKey(1), 2.0, 2.0, 2.0, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let b = primitive::block(OpKey(2), 2.0, 1.0, 1.0, &at(1.0, 0.5, 0.5))
            .unwrap()
            .0;
        let facing = |body: &Body, n: Vector3, d: f64| {
            body.faces()
                .find(|&f| {
                    let Some(Surface::Plane(pl)) = body.surface(body.faces[f].surface) else {
                        return false;
                    };
                    let z = pl.frame().z().get();
                    let sense = if body.faces[f].sense == crate::topo::Sense::Forward {
                        1.0
                    } else {
                        -1.0
                    };
                    (z * sense - n).length() < 1e-12
                        && (z.dot(pl.frame().origin() - Point3::ORIGIN) * sense - d).abs() < 1e-12
                })
                .unwrap()
        };
        let fa = facing(&a, Vector3::new(1.0, 0.0, 0.0), 2.0);
        let fb = facing(&b, Vector3::new(0.0, 1.0, 0.0), 1.5);
        ([a, b], (fa, fb))
    }

    #[test]
    fn no_glue_builds_the_same_table() {
        let (ops, _) = glue_blocks();
        let m = Meter::free(); // unmetered: a test
        let plain = build_capped(&ops, Scope::Operands, None, None, None, &m).unwrap();
        let empty = Glued::new();
        let glued = build_capped(&ops, Scope::Operands, None, None, Some(&empty), &m).unwrap();
        assert_eq!(format!("{plain:?}"), format!("{glued:?}"));
    }

    #[test]
    fn a_withheld_glued_seam_is_traced() {
        use crate::geom::{Curve2, Line, Line2, Point2, Vector2};
        use crate::intersect::{Seam, SeamKind};
        let (ops, (fa, fb)) = glue_blocks();
        let m = Meter::free(); // unmetered: a test
        let plain = build_capped(&ops, Scope::Operands, None, None, None, &m).unwrap();
        // The faces cross along x = 2, y = 1.5; a seam 1 mm off it is on
        // neither surface, so it is withheld.
        let line2 =
            || Curve2::Line2(Line2::new(Point2::new(0.0, 0.0), Vector2::new(1.0, 0.0)).unwrap());
        let seam = Seam {
            curve: Curve::Line(
                Line::new(Point3::new(2.001, 1.5, 0.5), Vector3::new(0.0, 0.0, 1.0)).unwrap(),
            ),
            interval: [0.0, 1.0],
            tolerance: 1e-8,
            pcurves: [(line2(), [0.0, 1.0]), (line2(), [0.0, 1.0])],
            kind: SeamKind::Glued,
            stopped: false,
            capped: false,
            smooth: true,
        };
        let glued: Glued = [(((0, fa), (1, fb)), vec![seam])].into();
        let traced = build_capped(&ops, Scope::Operands, None, None, Some(&glued), &m).unwrap();
        assert_eq!(format!("{plain:?}"), format!("{traced:?}"));
    }

    #[test]
    fn crossing_blocks() {
        let a = primitive::block(OpKey(1), 2.0, 2.0, 2.0, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let b = primitive::block(OpKey(2), 2.0, 1.0, 1.0, &at(1.0, 0.5, 0.5))
            .unwrap()
            .0;
        let ops = [a, b];
        let t = build(&ops, &crate::work::Meter::free()).unwrap(); // unmetered: a test
        sound(&ops, &t);
        // B's four long edges cross A's +x face.
        assert_eq!(t.vertices.len(), 8 + 8 + 4);
        assert_eq!(t.edges.len(), 12 + 16 + 4);
        let px = plane_face(
            &ops,
            0,
            Point3::new(2.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        );
        assert_eq!(t.faces[&px].interior.len(), 4);
        for (n, p) in [
            (Vector3::new(0.0, 1.0, 0.0), Point3::new(0.0, 0.5, 0.0)),
            (Vector3::new(0.0, 0.0, 1.0), Point3::new(0.0, 0.0, 1.5)),
        ] {
            let f = plane_face(&ops, 1, p, n);
            assert_eq!(t.faces[&f].interior.len(), 1);
            // Its long edges are cut where they leave A.
            let Boundary::Arcs(arcs) = &t.faces[&f].loops[0] else {
                panic!()
            };
            assert_eq!(arcs.len(), 6);
        }
    }

    #[test]
    fn flush_blocks_share_edges_and_rims() {
        // B sits on A's top, shifted half over its edge, flush with A's
        // front face.
        let a = primitive::block(OpKey(1), 2.0, 2.0, 1.0, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let b = primitive::block(OpKey(2), 2.0, 1.0, 1.0, &at(1.0, 0.0, 0.0))
            .unwrap()
            .0;
        let ops = [a, b];
        let t = build(&ops, &crate::work::Meter::free()).unwrap(); // unmetered: a test
        sound(&ops, &t);
        // A's top and B's top, A's bottom and B's bottom, A's front and
        // B's front, lie on one plane each.
        assert_eq!(t.coincident.len(), 3);
        // B's corners on A's front edges are A's edge points: the pieces
        // of A's and B's edges along the front are shared.
        let front_a = plane_face(&ops, 0, Point3::ORIGIN, Vector3::new(0.0, 1.0, 0.0));
        let front_b = plane_face(&ops, 1, Point3::ORIGIN, Vector3::new(0.0, 1.0, 0.0));
        let ges = |f: FaceRef| -> BTreeSet<GeId> {
            t.faces[&f]
                .loops
                .iter()
                .flat_map(|l| match l {
                    Boundary::Arcs(a) => a.iter().map(|x| x.0).collect(),
                    Boundary::Lone(_) => Vec::new(),
                })
                .collect()
        };
        let shared: Vec<GeId> = ges(front_a).intersection(&ges(front_b)).copied().collect();
        // Along the bottom (x from 1 to 2) and the top (x from 1 to 2).
        assert_eq!(shared.len(), 2, "{shared:?}");
        // A's +x side face lies inside B's region: B's front face gets
        // the piece of A's vertical edge at x = 2 inside it.
        assert_eq!(t.faces[&front_b].interior.len(), 1);
        assert_eq!(t.faces[&front_a].interior.len(), 1);
    }

    #[test]
    fn a_vertex_on_a_face_and_an_edge_on_an_edge() {
        // A small block standing on A's top with one corner at A's top
        // centre: its bottom face lies on A's top.
        let a = primitive::block(OpKey(1), 2.0, 2.0, 1.0, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let b = primitive::block(OpKey(2), 0.5, 0.5, 0.5, &at(1.0, 1.0, 1.0))
            .unwrap()
            .0;
        let ops = [a, b];
        let t = build(&ops, &crate::work::Meter::free()).unwrap(); // unmetered: a test
        sound(&ops, &t);
        assert_eq!(t.coincident.len(), 1);
        let top = plane_face(
            &ops,
            0,
            Point3::new(0.0, 0.0, 1.0),
            Vector3::new(0.0, 0.0, 1.0),
        );
        // B's bottom square is imprinted inside A's top.
        assert_eq!(t.faces[&top].interior.len(), 4);
        // No new vertices: B's corners are its own.
        assert_eq!(t.vertices.len(), 16);
        // A block touching A's top edge along its length from outside.
        let c = primitive::block(OpKey(3), 4.0, 1.0, 1.0, &at(-1.0, -1.0, 1.0))
            .unwrap()
            .0;
        let ops = [ops[0].clone(), c];
        let t = build(&ops, &crate::work::Meter::free()).unwrap(); // unmetered: a test
        sound(&ops, &t);
        // C's bottom-back edge runs along A's top-front edge: both are cut
        // at A's corners and share the piece between them.
        let shared = t.edges.iter().filter(|e| e.members.len() > 1).count();
        assert!(shared >= 1, "{shared}");
    }

    /// A box whose edges were moved 1e-5 off its faces and kept tolerant
    /// (design 299), and a block on it whose top is a micron above the
    /// box's, inside its edges' tubes: the block's top edge over the box's
    /// top and the stretch where the block's side meets the box's top are
    /// one global edge, so the micron strip of the block's side between
    /// them is no strip.
    #[test]
    fn an_edge_in_a_tolerant_face_and_a_stretch_beside_it_are_one() {
        let s = 0.01;
        let bx = primitive::block(OpKey(1), s, s, s, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let dir = |k: usize| {
            let v = [
                Vector3::new(1.0, 2.0, -1.0),
                Vector3::new(-2.0, 1.0, 1.0),
                Vector3::new(1.0, -1.0, 2.0),
                Vector3::new(2.0, 1.0, 1.0),
                Vector3::new(-1.0, -2.0, 1.0),
            ][k % 5];
            v * (1.0 / v.length())
        };
        let mut shape = crate::heal::seamed(&bx, 1e-7).unwrap();
        for e in 0..shape.edges.len() {
            let c =
                shape.curves[shape.edges[e].curve].transformed(&Rigid::translation(dir(e) * 1e-5));
            shape.curves.push(c);
            shape.edges[e].curve = shape.curves.len() - 1;
        }
        for v in 0..shape.vertices.len() {
            shape.vertices[v].point += dir(v + 2) * 5e-6;
        }
        let opts = crate::heal::HealOptions {
            tighten: false,
            ..crate::heal::HealOptions::default()
        };
        let (tolerant, _, _) = crate::heal::heal(OpKey(9), &shape, &opts).unwrap();
        let block = primitive::block(OpKey(6), s, s, s, &at(s / 2.0, 0.0, 1e-6))
            .unwrap()
            .0;
        let ops = [tolerant, block];
        let t = build(&ops, &crate::work::Meter::free()).unwrap(); // unmetered: a test
        // The block's edge over the box's top, along y at x = s / 2.
        let b = &ops[1];
        let edge = b
            .edges()
            .find(|&e| {
                let x = &b.edges[e];
                let m = b.curves[x.curve].point(0.5 * (x.interval[0] + x.interval[1]));
                (m.x - s / 2.0).abs() < 1e-12 && (m.z - (s + 1e-6)).abs() < 1e-12
            })
            .expect("the block's edge");
        let ge = t
            .edges
            .iter()
            .find(|g| g.members.contains(&Member::Edge(EdgeRef { op: 1, edge })))
            .expect("a global edge");
        assert!(
            ge.members
                .iter()
                .any(|m| matches!(m, Member::Stretch { .. })),
            "{:?}",
            ge.members
        );
    }
}

#[cfg(test)]
mod coincident_points_tests {
    use super::*;
    use crate::geom::Line;

    fn gv(p: Point3, tolerance: f64) -> Gv {
        Gv {
            point: p,
            tolerance,
            originals: Vec::new(),
            faces: BTreeSet::new(),
        }
    }

    /// #417's f186 in small: a carrier along x ends at an exact vertex
    /// (1, 0, 0), and a tolerant vertex 0.3 µm above it projects onto the
    /// same parameter. The piece between them would have no length, so the
    /// tolerant one leaves the carrier and the exact one, on it, stays;
    /// vertices a micron apart along it both stay.
    #[test]
    fn vertices_within_resolution_along_a_carrier_are_one_point_of_it() {
        let curve = Curve::Line(
            Line::through(Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)).unwrap(),
        );
        let gvs = vec![
            gv(Point3::new(0.0, 0.0, 0.0), 1e-8),
            gv(Point3::new(1.0, 0.0, 3e-7), 1.3e-6),
            gv(Point3::new(1.0, 0.0, 0.0), 1e-8),
            gv(Point3::new(0.5, 0.0, 0.0), 1e-8),
            gv(Point3::new(0.5 + 1e-6, 0.0, 0.0), 1e-8),
        ];
        let mut points = vec![(0.0, 0), (0.5, 3), (0.5 + 1e-6, 4), (1.0, 1), (1.0, 2)];
        drop_coincident(&mut points, &curve, &gvs);
        assert_eq!(points, [(0.0, 0), (0.5, 3), (0.5 + 1e-6, 4), (1.0, 2)]);
        // Either order: the one off the carrier goes.
        let mut points = vec![(1.0, 2), (1.0 + 1e-12, 1)];
        drop_coincident(&mut points, &curve, &gvs);
        assert_eq!(points, [(1.0, 2)]);
    }
}

#[cfg(test)]
mod corner_tests {
    use super::*;
    use crate::blend::{BlendKind, EdgeBlend, blend};
    use crate::geom::{Line, Rigid, Surface};
    use crate::name::OpKey;
    use crate::primitive;

    /// A unit block with its top `+x` edge filleted at 0.2: the fillet's
    /// face, with its corner at `(0.8, 0, 1)`, where the cylinder is
    /// tangent to the top's plane.
    fn filleted() -> (Body, FaceId) {
        let (b, _) = primitive::block(OpKey(1), 1.0, 1.0, 1.0, &Rigid::IDENTITY).unwrap();
        let mid = |e: crate::topo::EdgeId| {
            let x = &b.edges[e];
            b.curves[x.curve].point(0.5 * (x.interval[0] + x.interval[1]))
        };
        let e = b
            .edges()
            .min_by(|&x, &y| {
                let p = Point3::new(1.0, 0.5, 1.0);
                mid(x).distance(p).total_cmp(&mid(y).distance(p))
            })
            .unwrap();
        let edge = EdgeBlend {
            edge: b.edges[e].name,
            kind: BlendKind::Fillet { radius: 0.2 },
        };
        let (f, _) = blend(OpKey(2), &b, &[edge]).unwrap();
        let face = f
            .faces()
            .find(|&x| matches!(f.surfaces[f.faces[x].surface], Surface::Cylinder(_)))
            .unwrap();
        (f, face)
    }

    /// #585 in small: a line in the plane a fillet is tangent to, leaving
    /// the fillet's corner away from it, touches the fillet's surface only
    /// at the corner. The end within the touch reach of the corner is a
    /// touch: the corner is a hit, and the rest is searched (no hit).
    #[test]
    fn a_stretch_from_a_faces_corner_is_trimmed_there() {
        let (b, face) = filleted();
        let surface = &b.surfaces[b.faces[face].surface];
        let corner = Point3::new(0.8, 0.0, 1.0);
        let to = Point3::new(0.5, -0.3, 1.0);
        let line = Curve::Line(Line::through(corner, to).unwrap());
        let range = [0.0, corner.distance(to)];
        // unmetered: a unit test of the rule alone.
        let m = Meter::free();
        let hits = corner_trimmed(&b, face, &line, range, surface, LINEAR_RESOLUTION, &m)
            .expect("an end at a corner");
        assert_eq!(hits.len(), 1, "{hits:?}");
        match hits[0] {
            CurveHit::Point { t, point, .. } => {
                assert_eq!(t, 0.0);
                assert!(point.distance(corner) <= 1e-12);
            }
            ref h => panic!("{h:?}"),
        }
        // Reversed, the corner is its far end.
        let back = Curve::Line(Line::through(to, corner).unwrap());
        let hits = corner_trimmed(&b, face, &back, range, surface, LINEAR_RESOLUTION, &m).unwrap();
        assert_eq!(hits.len(), 1, "{hits:?}");
        // A line from the middle of the fillet's edge has no end at a
        // corner: not this rule's.
        let from = Point3::new(0.8, 0.5, 1.0);
        let line = Curve::Line(Line::through(from, Point3::new(0.5, 0.2, 1.0)).unwrap());
        let range = [0.0, 0.3 * 2f64.sqrt()];
        assert!(corner_trimmed(&b, face, &line, range, surface, LINEAR_RESOLUTION, &m).is_none());
    }
}
