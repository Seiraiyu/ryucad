//! Point in face: where a point of a face's surface lies against the
//! face, certified.
//!
//! A point within an edge's (or a vertex's) tolerance of the face's
//! boundary is on it. Otherwise a ray is cast in the face's parameter
//! plane, from the point towards a point of one of its own pcurves, so it
//! must meet the boundary, at the latest where it aims. Every pcurve, at
//! every shift by the surface's periods that the ray can reach, is cut
//! with the ray by certified roots ([`crate::geom::bernstein`]) of the
//! line's equation along its Bézier pieces. The first crossing decides:
//! a loop has its face on its left in the parameter plane when the face
//! uses its surface's natural normal, and on its right otherwise, so the
//! side the loop crosses from says which side the point is on. Two edges
//! that pass within their tolerances may have pcurves that cross over
//! there, so crossings of both that can't be told apart are passed by
//! together, and the next decides ([`Pinch`], #2416). A ray
//! whose first crossing can't be certified (it meets a vertex, touches a
//! pcurve, or two crossings can't be ordered) is abandoned for one aimed
//! elsewhere; when none settles it, the answer is
//! [`Failure::Uncertain`].

use super::Failure;
use super::broad::BoxTree;
use crate::geom::bernstein::{Bernstein, Root};
use crate::geom::chain2::Chain2;
use crate::geom::{Box3, Curve, Curve2, Line2, Point2, Point3, Vector2};
use crate::interval::Interval;
use crate::predicates::Sign;
use crate::topo::{Body, EdgeId, FaceId, Sense, VertexId};
use core::cell::Cell;

/// Where a point lies against a face.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Inside,
    Outside,
    /// Within the tolerance of a vertex of the face.
    OnVertex(VertexId),
    /// Within the tolerance of an edge of the face, away from its
    /// vertices.
    OnEdge(EdgeId),
}

/// Where the point at parameters `uv` of face `face`'s surface lies
/// against the face. Periodic parameters may be given at any shift.
pub fn point_in_face(body: &Body, face: FaceId, uv: Point2) -> Result<Place, Failure> {
    point_in_face_near(body, face, uv, 0.0)
}

/// [`point_in_face`] for a point known only to within `slack`: within
/// an edge's or a vertex's tolerance plus `slack` of it, it is on it. A
/// point of an intersection curve fitted with that tolerance is on an
/// edge fitted to the same curve.
pub(crate) fn point_in_face_near(
    body: &Body,
    face: FaceId,
    uv: Point2,
    slack: f64,
) -> Result<Place, Failure> {
    let f = body.face(face).ok_or(Failure::Uncertain)?;
    let surface = body.surface(f.surface).ok_or(Failure::Uncertain)?;
    let p = surface.point(uv.x, uv.y);
    if let Some(on) = on_boundary(body, face, p, slack) {
        return Ok(on);
    }
    let Some(l) = loops(body, face)? else {
        // Only lone vertices, or no loops at all: the whole surface.
        return Ok(Place::Inside);
    };
    l.locate(body, face, uv, &targets(&l.chains), None, &Cell::new(0))
}

/// Where a tolerant loop turns at a tolerant vertex: the end of one
/// pcurve and the start of the next (whole periods aside), and the
/// surface's first fundamental form there, which measures the vertex's
/// tolerance in the parameter plane.
#[derive(Clone, Copy, Debug)]
struct Corner {
    end: Point2,
    start: Point2,
    /// The first fundamental form at `end`: `e`, `f`, `g` of
    /// `e du² + 2f du dv + g dv²`, the squared length in model space of
    /// a step `(du, dv)`.
    form: [f64; 3],
    /// The vertex's tolerance, squared.
    tol2: f64,
}

impl Corner {
    /// The corner of a loop at a vertex of tolerance `tol`, between
    /// pcurve ends `a` and `b` (already a whole number of periods apart
    /// at most from where they meet): `None` where the surface's
    /// parameters collapse there (a pole), whose rows the rays read as
    /// they always did.
    fn new(surface: &crate::geom::Surface, a: Point2, b: Point2, tol: f64) -> Option<Self> {
        let (_, du, dv) = surface.eval_first(a.x, a.y);
        let (e, f, g) = (du.dot(du), du.dot(dv), dv.dot(dv));
        // The form's least eigenvalue, the parameter plane's least
        // stretch: where it collapses there is no corner (NaN too: a
        // broken stretch gives none).
        let least = 0.5 * ((e + g) - ((e - g) * (e - g) + 4.0 * f * f).sqrt());
        if least.is_nan() || least <= crate::tol::LINEAR_RESOLUTION * crate::tol::LINEAR_RESOLUTION
        {
            return None;
        }
        let tol2 = tol * tol;
        (e.is_finite() && f.is_finite() && g.is_finite() && tol2.is_finite()).then_some(Self {
            end: a,
            start: b,
            form: [e, f, g],
            tol2,
        })
    }

    /// The product of steps `p` and `q` under the corner's form.
    fn dot(&self, p: Vector2, q: Vector2) -> f64 {
        let [e, f, g] = self.form;
        e * p.x * q.x + f * (p.x * q.y + p.y * q.x) + g * p.y * q.y
    }

    /// True when `q` lies in the corner's tube: within the vertex's
    /// tolerance in model space, by the form, of the segment between its
    /// two ends, the corner moved by whole periods next to `q`. The form
    /// measures each direction as the surface stretches it (#1345: the
    /// least stretch in every direction gave a 0.5 mm cylinder's 4.5 µm
    /// corner a reach of 8.7 mm along its axis, across the whole face,
    /// and no ray settled).
    fn holds(&self, q: Point2, periods: [Option<f64>; 2]) -> bool {
        let shift = |x: f64, near: f64, per: Option<f64>| match per {
            Some(t) => x + ((near - x) / t).round() * t,
            None => x,
        };
        let a = Point2::new(
            shift(self.end.x, q.x, periods[0]),
            shift(self.end.y, q.y, periods[1]),
        );
        let ab = self.start - self.end;
        let aq = q - a;
        let len2 = self.dot(ab, ab);
        let t = if len2 > 0.0 {
            (self.dot(aq, ab) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let d = aq - ab * t;
        self.dot(d, d) <= self.tol2
    }
}

/// A face's loops as `point_in_face` reads them (plan 17.C split them
/// out so [`FaceIndex`] can keep them).
struct Loops {
    /// The pcurves' chains, then a tolerant loop's gaps.
    chains: Vec<Chain2>,
    /// The pcurves' edges, in the chains' order; the gaps have none.
    edges: Vec<EdgeId>,
    joints: Vec<Chain2>,
    /// A tolerant loop's corners at tolerant vertices: a crossing inside
    /// one settles nothing (#1031).
    corners: Vec<Corner>,
    periods: [Option<f64>; 2],
    left_is_inside: bool,
}

#[cfg(test)]
thread_local! {
    /// How many times [`loops`] walked a face's loops on this thread.
    pub(crate) static LOOPS_WALKED: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// The face's loops, read as `point_in_face` always read them; `None`
/// when no loop has a fin (only lone vertices, or no loops).
fn loops(body: &Body, face: FaceId) -> Result<Option<Loops>, Failure> {
    #[cfg(test)]
    LOOPS_WALKED.with(|n| n.set(n.get() + 1));
    let f = body.face(face).ok_or(Failure::Uncertain)?;
    let surface = body.surface(f.surface).ok_or(Failure::Uncertain)?;
    let (pu, pv) = surface.periods();
    let mut chains = Vec::new();
    let mut edges = Vec::new();
    let mut gaps = Vec::new();
    let mut joints = Vec::new();
    let mut corners = Vec::new();
    for l in body.face_loops(face) {
        let first = chains.len();
        let mut tolerant = false;
        for fin in body.loop_fins(l) {
            let fi = &body.fins[fin];
            let pc = fi.pcurve.ok_or(Failure::Uncertain)?;
            let e = &body.edges[fi.edge];
            tolerant |= e.tolerance.get() > crate::tol::TOUCH_TOLERANCE;
            let [s0, s1] = e.interval.map(|t| pc.param(t));
            let (a, b) = match fi.sense {
                Sense::Forward => (s0, s1),
                Sense::Reversed => (s1, s0),
            };
            chains.push(Chain2::new(&body.curves2[pc.curve], a, b));
            edges.push(fi.edge);
        }
        if tolerant {
            gaps.extend(closing(&chains[first..], [pu, pv]));
            corners.extend(loop_corners(body, surface, l, &chains[first..], [pu, pv]));
        } else {
            // Not boundary (an exact loop is read from its pcurves alone,
            // #345), but a ray through one settles nothing.
            joints.extend(closing(&chains[first..], [pu, pv]));
        }
    }
    if chains.is_empty() {
        return Ok(None);
    }
    // After the pcurves, so a face whose loops close takes the rays it
    // always took.
    chains.extend(gaps);
    Ok(Some(Loops {
        chains,
        edges,
        joints,
        corners,
        periods: [pu, pv],
        left_is_inside: f.sense == Sense::Forward,
    }))
}

impl Loops {
    /// Where `uv`, off the boundary, lies: the first ray aimed at
    /// `targets` that settles. `tree` (over the chains' boxes) only skips
    /// chains a ray can't reach.
    fn locate(
        &self,
        body: &Body,
        face: FaceId,
        uv: Point2,
        targets: &[Point2],
        tree: Option<&BoxTree>,
        tested: &Cell<u64>,
    ) -> Result<Place, Failure> {
        // A corner holding the point itself is no reason to doubt a ray:
        // every ray would start in it.
        let corners: Vec<Corner> = self
            .corners
            .iter()
            .copied()
            .filter(|c| !c.holds(uv, self.periods))
            .collect();
        let pinch = EdgePinch {
            body,
            surface: &body.surfaces[body.faces[face].surface],
            edges: &self.edges,
        };
        // A face as small as its edges' tolerances, or as narrow, has every
        // crossing near another, and the first rays settle nothing: then
        // the order the crossings come in is the best there is, as it is
        // for a disc 40 nm across.
        for pinch in [&pinch as &dyn Pinch, &Apart].into_iter().skip(usize::from(!PINCH.load(core::sync::atomic::Ordering::Relaxed))) {
            let ray = Rays {
                chains: &self.chains,
                joints: &self.joints,
                corners: &corners,
                periods: self.periods,
                tree,
                tested,
                pinch,
            };
            for &target in targets {
                if let Some(left) = ray.first_crossing(uv, target) {
                    return Ok(if left == self.left_is_inside {
                        Place::Inside
                    } else {
                        Place::Outside
                    });
                }
            }
        }
        Err(Failure::Uncertain)
    }
}

/// A face's boundary prepared once for many points (plan 17.C, #608: a
/// view's rays placed hits in a plate's top face by rebuilding its 1,000
/// loops each time). [`FaceIndex::place`] answers as
/// [`point_in_face_near`] does, from the same tests in the same order,
/// skipping only edges and chains whose boxes can't reach the point or
/// the ray.
pub(crate) struct FaceIndex {
    face: FaceId,
    /// The vertices `on_boundary` tries, in its order: point, tolerance.
    vertices: Vec<(VertexId, Point3, f64)>,
    /// The edges it tries, in its order, and a tree over their boxes.
    edges: Vec<EdgeId>,
    edge_tree: BoxTree,
    loops: Result<Option<Loops>, Failure>,
    targets: Vec<Point2>,
    /// The chains' boxes in the parameter plane (`z` = 0).
    chain_tree: BoxTree,
}

impl FaceIndex {
    pub(crate) fn new(body: &Body, face: FaceId) -> Self {
        let mut vertices = Vec::new();
        let mut edges = Vec::new();
        for l in body.face_loops(face) {
            if let Some(v) = body.loops[l].vertex {
                let vx = &body.vertices[v];
                vertices.push((v, vx.point, vx.tolerance.get()));
            }
            for fin in body.loop_fins(l) {
                let e = body.fins[fin].edge;
                let edge = &body.edges[e];
                for v in [edge.start, edge.end] {
                    let vx = &body.vertices[v];
                    vertices.push((v, vx.point, vx.tolerance.get()));
                }
                edges.push(e);
            }
        }
        let edge_tree = BoxTree::new(
            edges
                .iter()
                .enumerate()
                .map(|(k, &e)| (edge_reach(body, e), k))
                .collect(),
        );
        let loops = loops(body, face);
        let (targets, chain_tree) = match &loops {
            Ok(Some(l)) => (
                targets(&l.chains),
                BoxTree::new(
                    l.chains
                        .iter()
                        .enumerate()
                        .map(|(k, c)| {
                            (
                                Box3::new(
                                    Point3::new(c.lo.x, c.lo.y, 0.0),
                                    Point3::new(c.hi.x, c.hi.y, 0.0),
                                ),
                                k,
                            )
                        })
                        .collect(),
                ),
            ),
            _ => (Vec::new(), BoxTree::new(Vec::new())),
        };
        Self {
            face,
            vertices,
            edges,
            edge_tree,
            loops,
            targets,
            chain_tree,
        }
    }

    /// Where the point at `uv` lies against the face, as
    /// [`point_in_face_near`] says with the same `slack`.
    pub(crate) fn place(&self, body: &Body, uv: Point2, slack: f64) -> Result<Place, Failure> {
        match self.on_boundary(body, uv, slack)? {
            Some(near) => Ok(near),
            None => self.by_loops(body, uv, &Cell::new(0)),
        }
    }

    /// Whether [`FaceIndex::place`] says `Outside` with no slack. The
    /// loops are asked first: a search leaves out the parts outside the
    /// face, most of them far from it or inside it, and finding the
    /// nearest point of each edge costs more than a ray (#2189). `tested`
    /// counts the boundary pieces the rays read.
    pub(crate) fn is_outside(&self, body: &Body, uv: Point2, tested: &Cell<u64>) -> bool {
        matches!(self.by_loops(body, uv, tested), Ok(Place::Outside))
            && matches!(self.on_boundary(body, uv, 0.0), Ok(None))
    }

    /// Where the loops alone put the point at `uv`.
    fn by_loops(&self, body: &Body, uv: Point2, tested: &Cell<u64>) -> Result<Place, Failure> {
        match &self.loops {
            Ok(Some(l)) => l.locate(
                body,
                self.face,
                uv,
                &self.targets,
                Some(&self.chain_tree),
                tested,
            ),
            Ok(None) => Ok(Place::Inside),
            Err(e) => Err(*e),
        }
    }

    /// The vertex or edge of the face within its tolerance (plus `slack`)
    /// of the point at `uv`, if any.
    fn on_boundary(&self, body: &Body, uv: Point2, slack: f64) -> Result<Option<Place>, Failure> {
        let f = body.face(self.face).ok_or(Failure::Uncertain)?;
        let surface = body.surface(f.surface).ok_or(Failure::Uncertain)?;
        let p = surface.point(uv.x, uv.y);
        if let Some(&(v, _, _)) = self
            .vertices
            .iter()
            .find(|(_, q, tol)| q.distance(p) <= tol + slack)
        {
            return Ok(Some(Place::OnVertex(v)));
        }
        let probe = BoxTree::new(vec![(Box3::from_point(p).grow(slack), 0)]);
        for (k, _) in self.edge_tree.pairs_with(&probe) {
            let e = self.edges[k];
            let edge = &body.edges[e];
            if edge_distance(&body.curves[edge.curve], edge.interval, p)
                <= edge.tolerance.get() + slack
            {
                return Ok(Some(Place::OnEdge(e)));
            }
        }
        Ok(None)
    }
}

/// The vertex or edge of the face within its tolerance (plus `slack`) of
/// `p`, if any.
pub(crate) fn on_boundary(body: &Body, face: FaceId, p: Point3, slack: f64) -> Option<Place> {
    let mut edges = Vec::new();
    for l in body.face_loops(face) {
        if let Some(v) = body.loops[l].vertex {
            let vx = &body.vertices[v];
            if vx.point.distance(p) <= vx.tolerance.get() + slack {
                return Some(Place::OnVertex(v));
            }
        }
        for fin in body.loop_fins(l) {
            let e = body.fins[fin].edge;
            let edge = &body.edges[e];
            for v in [edge.start, edge.end] {
                let vx = &body.vertices[v];
                if vx.point.distance(p) <= vx.tolerance.get() + slack {
                    return Some(Place::OnVertex(v));
                }
            }
            edges.push(e);
        }
    }
    edges
        .into_iter()
        .find(|&e| {
            let edge = &body.edges[e];
            // Most edges of a face with many are nowhere near.
            edge_reach(body, e)
                .grow(slack)
                .intersects(&Box3::from_point(p))
                && edge_distance(&body.curves[edge.curve], edge.interval, p)
                    <= edge.tolerance.get() + slack
        })
        .map(Place::OnEdge)
}

/// A box no point within an edge's tolerance of its curve lies outside.
fn edge_reach(body: &Body, e: EdgeId) -> Box3 {
    let edge = &body.edges[e];
    let bx = body.curves[edge.curve].bounds(edge.interval);
    let scale = 1.0
        + bx.max()
            .to_vector()
            .length()
            .max(bx.min().to_vector().length());
    bx.grow(edge.tolerance.get() + 1e-9 * scale)
}

/// The distance from `p` to a curve over `[t0, t1]`: its nearest point if
/// that lies in the range, else the nearer end (and a NURBS's local
/// minima in the range).
pub(crate) fn edge_distance(c: &Curve, [t0, t1]: [f64; 2], p: Point3) -> f64 {
    let ends = c.point(t0).distance(p).min(c.point(t1).distance(p));
    let foot = c.project(p);
    let t = match c.period() {
        Some(per) => t0 + (foot.param - t0).rem_euclid(per),
        None => foot.param,
    };
    if t0 <= t && t <= t1 {
        return foot.distance.min(ends);
    }
    match c {
        Curve::Nurbs(n) => n
            .local_minima(p)
            .iter()
            .filter(|m| t0 <= m.param && m.param <= t1)
            .map(|m| m.distance)
            .fold(ends, f64::min),
        _ => ends,
    }
}

/// A tolerant loop's pcurves needn't meet: each gap between one's end
/// and the next one's start (past rounding, whole periods aside) closed
/// by a straight segment in the parameter plane, so a ray can't slip
/// through it uncounted (design 299). Only for a loop holding an edge
/// past [`crate::tol::TOUCH_TOLERANCE`]; a loop of edges within it (every
/// exact body's) is read from its pcurves alone, as it always was (issue
/// #345), and its gaps are only places a ray can't settle (`Rays::joints`,
/// #322).
fn closing(loop_: &[Chain2], periods: [Option<f64>; 2]) -> Vec<Chain2> {
    let n = loop_.len();
    let mut out = Vec::new();
    for k in 0..n {
        let last = &loop_[k].pieces[loop_[k].pieces.len() - 1];
        let a = Point2::ORIGIN + last.pts[last.pts.len() - 1].p;
        let b = Point2::ORIGIN + loop_[(k + 1) % n].pieces[0].pts[0].p;
        let snap = |x: f64, per: Option<f64>| match per {
            Some(q) => x - (x / q).round() * q,
            None => x,
        };
        let d = b - a;
        let d = Vector2::new(snap(d.x, periods[0]), snap(d.y, periods[1]));
        let scale = 1.0 + a.x.abs().max(a.y.abs());
        if d.length() <= 1e-12 * scale {
            continue;
        }
        if let Ok(line) = Line2::through(a, a + d) {
            out.push(Chain2::new(&Curve2::Line2(line), 0.0, d.length()));
        }
    }
    out
}

/// A tolerant loop's corners at its tolerant vertices (past
/// [`crate::tol::TOUCH_TOLERANCE`]), where one fin ends and the next
/// starts, in `chains`' order. Within a vertex's tube the loop's pcurves
/// may end apart and fold back across each other (#1031: a cone's rim
/// running on past where the torus's cut across it turned down), so
/// which side a crossing there leaves is not the face's.
fn loop_corners(
    body: &Body,
    surface: &crate::geom::Surface,
    l: crate::topo::LoopId,
    chains: &[Chain2],
    periods: [Option<f64>; 2],
) -> Vec<Corner> {
    let fins: Vec<_> = body.loop_fins(l).collect();
    let n = chains.len();
    let mut out = Vec::new();
    for (k, &fin) in fins.iter().enumerate().take(n) {
        let Some(v) = body.fin_end(fin) else {
            continue;
        };
        let tol = body.vertices[v].tolerance.get();
        if tol <= crate::tol::TOUCH_TOLERANCE {
            continue;
        }
        let last = &chains[k].pieces[chains[k].pieces.len() - 1];
        let a = Point2::ORIGIN + last.pts[last.pts.len() - 1].p;
        let b = Point2::ORIGIN + chains[(k + 1) % n].pieces[0].pts[0].p;
        let snap = |x: f64, per: Option<f64>| match per {
            Some(q) => x - (x / q).round() * q,
            None => x,
        };
        let d = b - a;
        let b = a + Vector2::new(snap(d.x, periods[0]), snap(d.y, periods[1]));
        out.extend(Corner::new(surface, a, b, tol));
    }
    out
}

/// Points of the pcurves to aim rays at: inside a piece, away from the
/// joints between pieces (where a crossing can't be certified), a
/// middle piece's middle first, then pieces a third and two thirds
/// along, at other fractions of them.
fn targets(chains: &[Chain2]) -> Vec<Point2> {
    let mut out = Vec::new();
    for (frac, local) in [(0.5, 0.5), (1.0 / 3.0, 0.4), (2.0 / 3.0, 0.6)] {
        for c in chains {
            let i = ((frac * c.pieces.len() as f64) as usize).min(c.pieces.len() - 1);
            let p = c.pieces[i].split(local)[1].pts[0].p;
            out.push(Point2::ORIGIN + p);
        }
    }
    out
}

/// Rays and pcurves crossing at less than this (the sine of the angle)
/// don't settle anything: rounding can put such a crossing anywhere.
const MIN_CROSSING: f64 = 1e-9;

/// True when the piece crosses the direction `d` at local parameter `s`
/// at an angle whose sine is over [`MIN_CROSSING`].
fn transversal(piece: &crate::geom::chain2::Piece2, s: f64, d: Vector2) -> bool {
    let [left, right] = piece.split(s.clamp(1e-9, 1.0 - 1e-9));
    let (a, b) = (left.pts[left.pts.len() - 2].p, right.pts[1].p);
    let tau = b - a;
    let len = tau.length();
    len > 0.0 && d.cross(tau).abs() > MIN_CROSSING * len
}

/// Below this the products in [`to_one_side`] could underflow by more
/// than its margin allows, so it never settles there: `2^-400`.
const SIDE_LEAST: f64 = f64::from_bits((1023 - 400) << 52);

/// Whether a box lies strictly to one side of the line through `p` with
/// unit normal `n`, by `f64` alone. `false` settles nothing. A piece in
/// such a box has every control point strictly to that side, so the
/// interval test in [`Rays::first_crossing`] would skip it too, after
/// more work: this changes the time a ray takes, never what it answers.
///
/// Proof. Let `u = 2^-53` and `M` the largest coordinate of `lo`, `hi`
/// and `p` in magnitude. With `c` the box's middle less `p` and `h` its
/// half-width along `n`, every point `x` of the box has `(x - p)·n`
/// within `h` of `c·n` exactly; the test asks `|c·n| > h + 1e-13 M` of
/// the rounded values.
/// - The box holds the control points exactly: its corners are the least
///   and greatest of the points before the shift by whole periods, and
///   shifting rounds both alike, which keeps their order.
/// - `n` is the line's own normal as it stands, so it has no error here;
///   its length is within `4 u` of one, so its parts are at most
///   `1 + 4 u` and add to at most `1.415`.
/// - Each of `c`'s coordinates is at most `2 M` and off by at most
///   `3 u M` (the halved sum by `u M`, the difference by `2 u M`). So
///   `c·n` is off by at most `3 × 1.415 u M` through them, `2 × 1.415 u M`
///   in its two products and `2 × 1.415 u M` in their sum: within
///   `14 u M`.
/// - `h` is likewise off by at most `6 u M` (its two widths, their
///   products and their sum), and the sum `h + 1e-13 M` by `3 u M`.
/// - Terms in `u²` and `n`'s length add less than `2 u M`, and underflow
///   at most `2^-1070`, far below `u M` from [`SIDE_LEAST`] on.
///
/// In all at most `25 u M`, some `2.8e-15 M`. The margin, `1e-13 M`, is
/// `900 u M`: 36 times that. So where this holds, `(x - p)·n` has one
/// strict sign over the whole box, and is at least `875 u M` in size. The
/// interval test's own widths are a few tens of `u M`, so it finds that
/// sign at every control point.
fn to_one_side(lo: Vector2, hi: Vector2, p: Point2, n: Vector2) -> bool {
    let most = [lo.x, lo.y, hi.x, hi.y, p.x, p.y]
        .iter()
        .fold(0.0f64, |m, x| m.max(x.abs()));
    if most < SIDE_LEAST {
        return false;
    }
    let c = Vector2::new((lo.x + hi.x) * 0.5 - p.x, (lo.y + hi.y) * 0.5 - p.y);
    let h = 0.5 * ((hi.x - lo.x) * n.x.abs() + (hi.y - lo.y) * n.y.abs());
    (c.x * n.x + c.y * n.y).abs() > h + 1e-13 * most
}

/// Where two crossings of a ray are too near to be told apart (#2416).
///
/// An edge is where two faces meet within its tolerance, and its pcurve
/// follows it within that. So where two edges of a face pass nearer each
/// other than their tolerances, their pcurves may cross over: between the
/// places where they cross, the strip they bound is inside out, and a ray
/// through it meets the wrong one first. A point millimetres away was put
/// on the wrong side by it. The order of the two says nothing there, but
/// they cross the ray opposite ways, so past both the side is what it was
/// before them, and the next crossing decides.
trait Pinch {
    /// Whether the crossings of chains `a.1` and `b.1` at the parameters
    /// `a.0` and `b.0` may be either way round.
    fn same(&self, a: (Point2, usize), b: (Point2, usize)) -> bool;

    /// How far past a point, along the unit direction `d`, a crossing may
    /// lie that is the same as one there.
    fn past(&self, at: Point2, d: Vector2) -> f64;
}

/// No two crossings are too near: every ray's first decides.
struct Apart;

impl Pinch for Apart {
    fn same(&self, _: (Point2, usize), _: (Point2, usize)) -> bool {
        false
    }

    fn past(&self, _: Point2, _: Vector2) -> f64 {
        0.0
    }
}

/// [`Pinch`] as a face's edges' tolerances say.
struct EdgePinch<'a> {
    body: &'a Body,
    surface: &'a crate::geom::Surface,
    /// Each chain's edge, for those that have one.
    edges: &'a [EdgeId],
}

impl EdgePinch<'_> {
    fn tolerance(&self, e: EdgeId) -> f64 {
        self.body.edges[e]
            .tolerance
            .get()
            .max(crate::tol::LINEAR_RESOLUTION)
    }
}

impl Pinch for EdgePinch<'_> {
    /// When each crossing is within `2 a + b` of the other's edge, `a` and
    /// `b` its own edge's tolerance and the other's: it lies on a pcurve,
    /// within `a` of its edge, which is within `a` of where the faces
    /// meet, and the other edge is within `b` of it. How far apart the two
    /// are doesn't count: a ray that grazes two close lines crosses them
    /// far apart. Two crossings of one edge are near it both, so they must
    /// be that near each other.
    fn same(&self, (a, i): (Point2, usize), (b, j): (Point2, usize)) -> bool {
        let (Some(&e), Some(&f)) = (self.edges.get(i), self.edges.get(j)) else {
            return false;
        };
        let (p, q) = (self.surface.point(a.x, a.y), self.surface.point(b.x, b.y));
        if e == f {
            return p.distance(q) <= 3.0 * self.tolerance(e);
        }
        let near = |p: Point3, own: EdgeId, other: EdgeId| {
            let reach = 2.0 * self.tolerance(own) + self.tolerance(other);
            let edge = &self.body.edges[other];
            edge_reach(self.body, other)
                .grow(reach)
                .intersects(&Box3::from_point(p))
                && edge_distance(&self.body.curves[edge.curve], edge.interval, p) <= reach
        };
        near(p, e, f) && near(q, f, e)
    }

    /// A hundred times the farthest that [`EdgePinch::same`] allows: a ray
    /// over 0.6 degrees from two parallel lines that near crosses both.
    fn past(&self, at: Point2, d: Vector2) -> f64 {
        let most = self
            .edges
            .iter()
            .fold(0.0f64, |m, &e| m.max(self.tolerance(e)));
        let (_, du, dv) = self.surface.eval_first(at.x, at.y);
        let speed = (du * d.x + dv * d.y).length();
        if speed > 0.0 {
            300.0 * most / speed
        } else {
            f64::INFINITY
        }
    }
}

#[doc(hidden)]
pub static PINCH: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
#[doc(hidden)]
pub static FLIPS: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

/// `target` moved by whole periods next to `p`.
fn moved(target: Point2, p: Point2, periods: [Option<f64>; 2]) -> Point2 {
    let shift = |x: f64, near: f64, per: Option<f64>| match per {
        Some(q) => x + ((near - x) / q).round() * q,
        None => x,
    };
    Point2::new(shift(target.x, p.x, periods[0]), shift(target.y, p.y, periods[1]))
}

/// Scratch (#2416): the pairs of a face's edges whose pcurves cross over
/// each other within what the edges promise, each with the length in
/// metres over which they lie the wrong way round.
#[doc(hidden)]
pub fn crossed(body: &Body, face: FaceId) -> Vec<(EdgeId, EdgeId, f64)> {
    let f = &body.faces[face];
    let surface = &body.surfaces[f.surface];
    let (pu, pv) = surface.periods();
    let fins: Vec<_> = body.face_loops(face).flat_map(|l| body.loop_fins(l)).collect();
    let near = |x: f64, to: f64, per: Option<f64>| per.map_or(x, |q| x + ((to - x) / q).round() * q);
    let mut out = Vec::new();
    for (i, &a) in fins.iter().enumerate() {
        for &b in fins.iter().skip(i + 1) {
            let (ea, eb) = (body.fins[a].edge, body.fins[b].edge);
            if ea == eb { continue; }
            let (ga, gb) = (&body.edges[ea], &body.edges[eb]);
            let bound = 2.0 * ga.tolerance.get() + gb.tolerance.get();
            if !edge_reach(body, ea).grow(bound).intersects(&edge_reach(body, eb)) { continue; }
            let (Some(pa), Some(pb)) = (body.fins[a].pcurve, body.fins[b].pcurve) else { continue };
            let on = |pc: &crate::topo::Pcurve, t: f64| body.curves2[pc.curve].point(pc.param(t));
            let [b0, b1] = gb.interval;
            let back = if body.fins[b].sense == Sense::Forward { 1.0 } else { -1.0 };
            let [a0, a1] = ga.interval;
            // 129 places, closer together towards the ends.
            let at = |k: usize| { let x = k as f64 / 128.0; a0 + (a1 - a0) * (0.5 - 0.5 * crate::math::cos(core::f64::consts::PI * x)) };
            let (mut left, mut right, mut last) = (0.0f64, 0.0f64, None::<Point3>);
            for k in 1..128 {
                let q = on(&pa, at(k));
                let p = surface.point(q.x, q.y);
                let step = last.map_or(0.0, |l: Point3| l.distance(p));
                last = Some(p);
                if !edge_reach(body, eb).grow(bound).intersects(&Box3::from_point(p)) { continue; }
                let c = &body.curves[gb.curve];
                let foot = |t: f64| c.point(t).distance(p);
                // The nearest of 33 places, then halved down on.
                let (mut best, mut h) = (b0, (b1 - b0) / 32.0);
                for m in 0..=32 { let t = b0 + h * f64::from(m); if foot(t) < foot(best) { best = t; } }
                for _ in 0..60 { for t in [best - h, best + h] { let t = t.clamp(b0, b1); if foot(t) < foot(best) { best = t; } } h *= 0.6; }
                if foot(best) > bound || best - b0 < 1e-6 * (b1 - b0) || b1 - best < 1e-6 * (b1 - b0) { continue; }
                let d = 1e-4 * (b1 - b0);
                let (lo, hi, mid) = (on(&pb, (best - d).max(b0)), on(&pb, (best + d).min(b1)), on(&pb, best));
                let (q, _) = (Point2::new(near(q.x, mid.x, pu), near(q.y, mid.y, pv)), ());
                let (_, du, dv) = surface.eval_first(mid.x, mid.y);
                let to3 = |w: Vector2| du * w.x + dv * w.y;
                let (along, off) = (to3((hi - lo) * back), to3(q - mid));
                let Some(along) = along.normalize() else { continue };
                // Left of `b`, by the surface's natural normal.
                let side = du.cross(dv).normalize().map_or(0.0, |n| n.get().cross(along.get()).dot(off));
                if side > 2e-10 { left += step; } else if side < -2e-10 { right += step; }
            }
            if left > 0.0 && right > 0.0 { out.push((ea, eb, left.min(right))); }
        }
    }
    out
}

struct Rays<'a> {
    chains: &'a [Chain2],
    /// Where consecutive pcurves of a loop within `TOUCH_TOLERANCE` end
    /// apart, the segments joining them ([`closing`]'s): a ray passing
    /// through one may slip between the pcurves uncounted, so it settles
    /// nothing (#322: a healed torus sector's corner 2.4e-9 m open, where
    /// a ray along its bottom edge read a point outside as inside).
    joints: &'a [Chain2],
    /// A tolerant loop's corners ([`loop_corners`]) not holding the ray's
    /// start: a crossing inside one settles nothing.
    corners: &'a [Corner],
    periods: [Option<f64>; 2],
    /// A tree over the chains' boxes: on a face with no period, only the
    /// chains whose box meets the ray's are read (plan 17.C).
    tree: Option<&'a BoxTree>,
    /// Counts the pieces in the ray's box, each read against its line:
    /// what a ray's time goes by on a long boundary.
    tested: &'a Cell<u64>,
    pinch: &'a dyn Pinch,
}

impl Rays<'_> {
    /// Casts a ray from `p` through `target` (moved by whole periods next
    /// to `p`), a little past it. `Some(left)` when its first crossing,
    /// past any the face's [`Pinch`] can't tell apart, is certified, `left` when the pcurve crosses it moving to its left
    /// (so `p` is on the pcurve's left), `None` when the ray settles
    /// nothing.
    fn first_crossing(&self, p: Point2, target: Point2) -> Option<bool> {
        crate::timing::count_ray(crate::timing::Ray::Cast);
        let shift = |x: f64, near: f64, per: Option<f64>| match per {
            Some(q) => x + ((near - x) / q).round() * q,
            None => x,
        };
        let q = Point2::new(
            shift(target.x, p.x, self.periods[0]),
            shift(target.y, p.y, self.periods[1]),
        );
        let d = q - p;
        let len = d.length();
        if len == 0.0 {
            return None;
        }
        let d = d / len;
        let reach = len * 1.01;
        let n = Vector2::new(-d.y, d.x);
        // Far enough to meet both edges where the target is in a pinch; no
        // test's own margin grows with it.
        let far = reach + self.pinch.past(q, d).min(10.0 * len);
        let end = p + d * far;
        // The ray's box, grown by the reach the joint test below takes: a
        // ray along a parameter line has a box of no width, and two
        // pcurves meeting on that line may end an ulp either side of it,
        // so neither box would hold the ray and it would slip through
        // their joint uncounted (a hole's half circle beside a plate's
        // edge read inside its wall, #318).
        let near = 1e-9 * reach.max(1.0);
        let (lo, hi) = (
            Vector2::new(p.x.min(end.x) - near, p.y.min(end.y) - near),
            Vector2::new(p.x.max(end.x) + near, p.y.max(end.y) + near),
        );
        // (along the ray, as an interval; left; the chain), and whether anything
        // left unsettled lies in reach.
        let mut hits: Vec<(Interval, bool, usize)> = Vec::new();
        let mut unsettled: Vec<Interval> = Vec::new();
        let picked: Vec<usize> = match self.tree {
            Some(t) if self.periods == [None, None] => {
                let g = 2.0 * near;
                let probe = BoxTree::new(vec![(
                    Box3::new(
                        Point3::new(lo.x - g, lo.y - g, 0.0),
                        Point3::new(hi.x + g, hi.y + g, 0.0),
                    ),
                    0,
                )]);
                t.pairs_with(&probe).into_iter().map(|(k, _)| k).collect()
            }
            _ => (0..self.chains.len()).collect(),
        };
        for (chain, c) in picked.iter().map(|&k| (k, &self.chains[k])) {
            for (du, dv) in self.shifts(c, lo, hi) {
                let off = Vector2::new(du, dv);
                // A ray through a joint between pcurves settles nothing
                // there: their ends differ by rounding, and the ray may
                // slip between them uncounted (or cross both).
                let last = &c.pieces[c.pieces.len() - 1];
                for end in [c.pieces[0].pts[0].p, last.pts[last.pts.len() - 1].p] {
                    let w = end + off - p.to_vector();
                    let a = w.dot(d);
                    if w.dot(n).abs() <= near && a >= -1e-9 * reach && a <= far {
                        unsettled.push(Interval::new(a - near, a + near)?);
                    }
                }
                for piece in &c.pieces {
                    crate::timing::count_ray(crate::timing::Ray::Piece);
                    let (plo, phi) = piece.hull();
                    let (plo, phi) = (plo + off, phi + off);
                    if phi.x < lo.x || plo.x > hi.x || phi.y < lo.y || plo.y > hi.y {
                        continue;
                    }
                    crate::timing::count_ray(crate::timing::Ray::InBox);
                    self.tested.set(self.tested.get() + 1);
                    if to_one_side(plo, phi, p, n) {
                        continue;
                    }
                    let pt = Interval::point;
                    let at = |k: usize| {
                        let h = piece.pts[k];
                        let x = pt(h.p.x + off.x) - pt(p.x);
                        let y = pt(h.p.y + off.y) - pt(p.y);
                        (x, y, h.w)
                    };
                    let coeff = |k: usize| {
                        let (x, y, w) = at(k);
                        (x * pt(n.x) + y * pt(n.y)) * pt(w)
                    };
                    // A piece whose control points all lie strictly to one
                    // side of the ray's line has no root there (its hull
                    // does): the test `roots` makes first, without its
                    // allocations (#2066, ryukei 36.B).
                    if let Some(s) = coeff(0).sign().filter(|&s| s != Sign::Zero)
                        && (1..piece.pts.len()).all(|k| coeff(k).sign() == Some(s))
                    {
                        continue;
                    }
                    let coeffs: Vec<Interval> = (0..piece.pts.len()).map(coeff).collect();
                    crate::timing::count_ray(crate::timing::Ray::Roots);
                    let poly = Bernstein::new(coeffs);
                    for r in poly.roots(1e-12) {
                        let [s0, s1] = r.range();
                        // Where along the ray the bracket lies.
                        let along = |s: f64| {
                            let q = if s <= 0.0 {
                                piece.pts[0].p
                            } else if s >= 1.0 {
                                piece.pts[piece.pts.len() - 1].p
                            } else {
                                piece.split(s)[1].pts[0].p
                            };
                            (q + off - p.to_vector()).dot(d)
                        };
                        let (a, b) = (along(s0), along(s1));
                        let span = Interval::new(a.min(b), a.max(b))?;
                        let span =
                            Interval::new(span.lo() - 1e-12 * reach, span.hi() + 1e-12 * reach)?;
                        if span.hi() < 0.0 || span.lo() > far {
                            continue;
                        }
                        // A crossing counts only where it is pinned down: a
                        // pcurve nearly along the ray leaves a simple root
                        // whose bracket can't be narrowed.
                        let pinned = span.hi() - span.lo() <= 1e-9 * reach.max(1.0)
                            && transversal(piece, (s0 + s1) / 2.0, d);
                        let cornered = || {
                            let q = p + d * (0.5 * (span.lo() + span.hi()));
                            self.corners.iter().any(|c| c.holds(q, self.periods))
                        };
                        match r {
                            Root::Simple { rising, .. }
                                if span.lo() > 0.0 && pinned && !cornered() =>
                            {
                                hits.push((span, rising, chain))
                            }
                            _ => unsettled.push(span),
                        }
                    }
                }
            }
        }
        for c in self.joints {
            for (du, dv) in self.shifts(c, lo, hi) {
                let off = Vector2::new(du, dv);
                let piece = &c.pieces[0];
                let a = piece.pts[0].p + off - p.to_vector();
                let b = piece.pts[piece.pts.len() - 1].p + off - p.to_vector();
                // Its ends' sides of the ray's line, and where along the
                // ray it crosses that line.
                let (sa, sb) = (a.dot(n), b.dot(n));
                if (sa > near && sb > near) || (sa < -near && sb < -near) {
                    continue;
                }
                let (ta, tb) = (a.dot(d), b.dot(d));
                let at = if sa != sb {
                    ta + (tb - ta) * (sa / (sa - sb)).clamp(0.0, 1.0)
                } else {
                    ta.min(tb)
                };
                if at < -near || at > far {
                    continue;
                }
                let wide = (ta - tb).abs() + near;
                unsettled.push(Interval::new(at - wide, at + wide)?);
            }
        }
        hits.sort_by(|x, y| x.0.lo().total_cmp(&y.0.lo()));
        let at = |h: &(Interval, bool, usize)| (p + d * (0.5 * (h.0.lo() + h.0.hi())), h.2);
        // Crossings passed by with an opposite one too near to tell apart,
        // which needn't be the next: two pinches side by side can come as
        // both one way, then both the other. An outline's crossings
        // alternate, so at an opposite one near none of those kept, the
        // first kept decides.
        let mut kept: Vec<usize> = Vec::new();
        for (k, h) in hits.iter().enumerate() {
            if kept.last().is_none_or(|&l| hits[l].1 == h.1) {
                kept.push(k);
                continue;
            }
            let near = |&l: &usize| self.pinch.same(at(&hits[l]), at(h));
            let Some(l) = kept.iter().rposition(near) else {
                break;
            };
            kept.remove(l);
            FLIPS.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        }
        let k = *kept.first()?;
        let (first, left, _) = hits[k];
        let clear = |x: &Interval| x.lo() > first.hi();
        if hits[k + 1..].iter().all(|h| clear(&h.0)) && unsettled.iter().all(clear) {
            Some(left)
        } else {
            None
        }
    }

    /// The shifts by whole periods that bring chain `c` into the box.
    fn shifts(&self, c: &Chain2, lo: Vector2, hi: Vector2) -> Vec<(f64, f64)> {
        let range = |per: Option<f64>, clo: f64, chi: f64, lo: f64, hi: f64| -> Vec<f64> {
            match per {
                None => vec![0.0],
                Some(q) => {
                    let first = ((lo - chi) / q).ceil() as i64;
                    let last = ((hi - clo) / q).floor() as i64;
                    (first..=last).map(|k| k as f64 * q).collect()
                }
            }
        };
        let us = range(self.periods[0], c.lo.x, c.hi.x, lo.x, hi.x);
        let vs = range(self.periods[1], c.lo.y, c.hi.y, lo.y, hi.y);
        us.iter()
            .flat_map(|&u| vs.iter().map(move |&v| (u, v)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{Point3, Rigid, Vector3};
    use crate::name::OpKey;
    use crate::primitive;
    use core::f64::consts::{FRAC_PI_2, PI};

    /// Crossings of different chains within `0` of each other may be
    /// either way round.
    struct Within(f64);

    impl Pinch for Within {
        fn same(&self, (a, i): (Point2, usize), (b, j): (Point2, usize)) -> bool {
            i != j && a.distance(b) <= self.0
        }

        fn past(&self, _: Point2, _: Vector2) -> f64 {
            10.0 * self.0
        }
    }

    /// #2416: a square whose left side has a notch cut in from its right,
    /// the notch's end crossed over the left side by 1e-8. A ray through
    /// the crossed strip meets the notch's end first, from the wrong side.
    #[test]
    fn a_ray_through_a_crossed_strip_reads_the_next_edge() {
        let chains: Vec<Chain2> = [
            [(0.0, 0.0), (1.0, 0.0)],
            [(1.0, 0.0), (1.0, 0.4)],
            [(1.0, 0.4), (-1e-8, 0.4)],
            [(-1e-8, 0.4), (-1e-8, 0.6)],
            [(-1e-8, 0.6), (1.0, 0.6)],
            [(1.0, 0.6), (1.0, 1.0)],
            [(1.0, 1.0), (0.0, 1.0)],
            [(0.0, 1.0), (0.0, 0.0)],
        ]
        .iter()
        .map(|&[a, b]| {
            let (a, b) = (Point2::new(a.0, a.1), Point2::new(b.0, b.1));
            let l = Line2::through(a, b).unwrap();
            Chain2::new(&Curve2::Line2(l), 0.0, a.distance(b))
        })
        .collect();
        let tested = Cell::new(0);
        let rays = |pinch: &'static dyn Pinch| Rays {
            chains: &chains,
            joints: &[],
            corners: &[],
            periods: [None, None],
            tree: None,
            tested: &tested,
            pinch,
        };
        // From the left, outside, at the bottom's far part: through the
        // strip, then the notch's lower side from within the notch.
        let (from, target) = (Point2::new(-0.5, 0.65), Point2::new(0.7, 0.4));
        assert_eq!(rays(&Apart).first_crossing(from, target), Some(true));
        assert_eq!(
            rays(&Within(1e-7)).first_crossing(from, target),
            Some(false)
        );
        // Aimed at the strip itself from 3e-7 away, its other side past
        // the target by more than a hundredth of the way.
        let (from, target) = (Point2::new(-3e-7, 0.5), Point2::new(-1e-8, 0.5));
        assert_eq!(rays(&Apart).first_crossing(from, target), Some(true));
        assert_eq!(rays(&Within(1e-7)).first_crossing(from, target), None);
        // A point of the face is as it was.
        let (from, target) = (Point2::new(0.5, 0.2), Point2::new(0.0, 0.3));
        assert_eq!(rays(&Within(1e-7)).first_crossing(from, target), Some(true));
    }

    /// Two slots side by side, all four sides within tolerance: the second
    /// slot's near side is crossed over the first's far one, so a ray meets
    /// two crossings one way and then two the other. All four are passed.
    #[test]
    fn two_crossed_strips_side_by_side_are_passed_together() {
        // A square with slots of no certain width at 0, 1e-8 and 2e-8 in
        // from its left side: each line runs up or down through y = 0.5.
        let line = |x: f64, up: bool| {
            let (a, b) = (Point2::new(x, 0.1), Point2::new(x, 0.9));
            let (a, b) = if up { (a, b) } else { (b, a) };
            Chain2::new(&Curve2::Line2(Line2::through(a, b).unwrap()), 0.0, 0.8)
        };
        let run = |ways: &[bool], far: bool| {
            let mut chains: Vec<Chain2> = (0..ways.len())
                .map(|k| line(1e-8 * k as f64, ways[k]))
                .collect();
            chains.push(line(0.5, far));
            let rays = Rays {
                chains: &chains,
                joints: &[],
                corners: &[],
                periods: [None, None],
                tree: None,
                tested: &Cell::new(0),
                pinch: &Within(1e-7),
            };
            rays.first_crossing(Point2::new(-0.5, 0.5), Point2::new(0.5, 0.5))
        };
        for way in [true, false] {
            let back = !way;
            // As they truly lie, then crossed over: the first crossing met
            // runs the wrong way, and the far side decides.
            let truly = run(&[back, way, back, way], back);
            assert_eq!(truly, Some(back));
            assert_eq!(run(&[way, back, way, back], back), truly);
            assert_eq!(run(&[way, way, back, back], back), truly);
            assert_eq!(run(&[way, way, way, back, back, back], back), truly);
            // One over: a line that nothing passes decides.
            assert_eq!(run(&[way, way, back], back), Some(way));
            assert_eq!(run(&[way, way], back), Some(way));
        }
    }

    fn face_on(body: &Body, pred: impl Fn(&crate::geom::Surface) -> bool) -> FaceId {
        body.faces()
            .find(|&f| pred(&body.surfaces[body.faces[f].surface]))
            .expect("a face")
    }

    #[test]
    fn a_block_face() {
        let (b, _) = primitive::block(OpKey(1), 2.0, 3.0, 4.0, &Rigid::IDENTITY).unwrap();
        for f in b.faces().collect::<Vec<_>>() {
            let s = &b.surfaces[b.faces[f].surface];
            // The face's centre is inside, a point well off its side is out.
            let centre = b
                .face_loops(f)
                .flat_map(|l| b.loop_fins(l).collect::<Vec<_>>())
                .map(|fin| b.vertices[b.start_of(fin)].point.to_vector())
                .fold(crate::geom::Vector3::ZERO, |a, v| a + v)
                / 4.0;
            let (u, v) = s.project(Point3::ORIGIN + centre).param;
            assert_eq!(point_in_face(&b, f, Point2::new(u, v)), Ok(Place::Inside));
            assert_eq!(
                point_in_face(&b, f, Point2::new(u + 10.0, v)),
                Ok(Place::Outside)
            );
            assert_eq!(
                point_in_face(&b, f, Point2::new(u, v - 7.0)),
                Ok(Place::Outside)
            );
        }
        // On an edge and at a corner.
        let f = b.faces().next().unwrap();
        let fin = b.loop_fins(b.face_loops(f).next().unwrap()).next().unwrap();
        let e = b.fins[fin].edge;
        let mid = {
            let edge = &b.edges[e];
            b.curves[edge.curve].point((edge.interval[0] + edge.interval[1]) / 2.0)
        };
        let s = &b.surfaces[b.faces[f].surface];
        let (u, v) = s.project(mid).param;
        assert_eq!(
            point_in_face(&b, f, Point2::new(u, v)),
            Ok(Place::OnEdge(e))
        );
        let corner = b.edges[e].start;
        let (u, v) = s.project(b.vertices[corner].point).param;
        assert_eq!(
            point_in_face(&b, f, Point2::new(u, v)),
            Ok(Place::OnVertex(corner))
        );
    }

    #[test]
    fn points_on_an_edge_carried_on() {
        // Rays aimed along the edge's own line meet it end on: no crossing.
        let (b, _) = primitive::block(OpKey(1), 2.0, 2.0, 2.0, &Rigid::IDENTITY).unwrap();
        for f in b.faces().collect::<Vec<_>>() {
            let s = b.surfaces[b.faces[f].surface].clone();
            for l in b.face_loops(f).collect::<Vec<_>>() {
                for fin in b.loop_fins(l).collect::<Vec<_>>() {
                    let e = &b.edges[b.fins[fin].edge];
                    let c = &b.curves[e.curve];
                    for t in [e.interval[0] - 0.7, e.interval[1] + 0.4] {
                        let (u, v) = s.project(c.point(t)).param;
                        assert_eq!(point_in_face(&b, f, Point2::new(u, v)), Ok(Place::Outside));
                    }
                }
            }
        }
    }

    #[test]
    fn a_cylinder_side_is_a_band() {
        let (b, _) = primitive::cylinder(OpKey(1), 1.0, 2.0, &Rigid::IDENTITY).unwrap();
        let side = face_on(&b, |s| matches!(s, crate::geom::Surface::Cylinder(_)));
        for u in [0.0, 1.0, 3.0, 6.0, 6.25, -2.0, 20.0] {
            assert_eq!(
                point_in_face(&b, side, Point2::new(u, 1.0)),
                Ok(Place::Inside),
                "{u}"
            );
            assert_eq!(
                point_in_face(&b, side, Point2::new(u, 2.5)),
                Ok(Place::Outside)
            );
            assert_eq!(
                point_in_face(&b, side, Point2::new(u, -0.5)),
                Ok(Place::Outside)
            );
        }
    }

    #[test]
    fn spheres_and_tori_have_no_loops() {
        let (b, _) = primitive::sphere(OpKey(1), 1.0, &Rigid::IDENTITY).unwrap();
        let f = b.faces().next().unwrap();
        assert_eq!(
            point_in_face(&b, f, Point2::new(1.0, FRAC_PI_2 - 0.1)),
            Ok(Place::Inside)
        );
        let (b, _) = primitive::torus(OpKey(1), 3.0, 1.0, &Rigid::IDENTITY).unwrap();
        let f = b.faces().next().unwrap();
        assert_eq!(
            point_in_face(&b, f, Point2::new(1.0, PI)),
            Ok(Place::Inside)
        );
    }

    #[test]
    fn a_cone_tip_face() {
        let (b, _) = primitive::cone(OpKey(1), 1.0, 2.0, &Rigid::IDENTITY).unwrap();
        let side = face_on(&b, |s| matches!(s, crate::geom::Surface::Cone(_)));
        let s = b.surfaces[b.faces[side].surface].clone();
        for (z, want) in [
            (0.5, Place::Inside),
            (1.9, Place::Inside),
            (2.5, Place::Outside),
            (-0.5, Place::Outside),
        ] {
            let (u, v) = s.project(Point3::new(0.0, 1.0, z)).param;
            let got = point_in_face(&b, side, Point2::new(u, v)).unwrap();
            assert!(
                got == want || matches!(got, Place::OnVertex(_)) && z > 1.9,
                "{z}: {got:?}"
            );
        }
    }

    #[test]
    fn a_tolerant_corner_has_no_gap_a_ray_slips_through() {
        // The probe's box: edges moved 1e-6 off their faces and kept
        // tolerant, so its top's pcurves don't meet at the corners.
        let (bx, _) =
            crate::primitive::block(OpKey(1), 0.01, 0.01, 0.01, &Rigid::IDENTITY).unwrap();
        let mut s = crate::heal::seamed(&bx, 1e-7).unwrap();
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
        for e in 0..s.edges.len() {
            let c = s.curves[s.edges[e].curve].transformed(&Rigid::translation(dir(e) * 1e-6));
            s.curves.push(c);
            s.edges[e].curve = s.curves.len() - 1;
        }
        for v in 0..s.vertices.len() {
            s.vertices[v].point += dir(v + 2) * 5e-7;
        }
        let opts = crate::heal::HealOptions {
            tighten: false,
            ..crate::heal::HealOptions::default()
        };
        let (t, _, _) = crate::heal::heal(OpKey(9), &s, &opts).unwrap();
        let p = Point3::new(0.0125, 0.01, 0.01);
        let top = t
            .faces()
            .find(|&f| {
                let surface = t.surface(t.face(f).unwrap().surface).unwrap();
                surface.distance(p) < 1e-5
                    && surface.distance(Point3::new(0.005, 0.005, 0.01)) < 1e-5
            })
            .unwrap();
        let surface = t.surface(t.face(top).unwrap().surface).unwrap();
        let (u, v) = surface.project(p).param;
        assert_eq!(
            point_in_face(&t, top, Point2::new(u, v)).unwrap(),
            Place::Outside
        );
        let (u, v) = surface.project(Point3::new(0.005, 0.005, 0.01)).param;
        assert_eq!(
            point_in_face(&t, top, Point2::new(u, v)).unwrap(),
            Place::Inside
        );
    }

    /// A ray along a parameter line through a joint of two pcurves whose
    /// ends fall an ulp either side of the line (a hole's wall, its rim
    /// two circles meeting at the half turn: #318's owner case) meets the
    /// joint: it settles nothing there, never slipping through to the
    /// pcurve beyond and reading the far side's verdict.
    #[test]
    fn a_ray_along_a_parameter_line_meets_a_joint_an_ulp_off_it() {
        let line = |a: Point2, b: Point2| {
            let l = Line2::through(a, b).unwrap();
            Chain2::new(&Curve2::Line2(l), 0.0, a.distance(b))
        };
        let below = PI - 4.0 * f64::EPSILON;
        let above = PI + 4.0 * f64::EPSILON;
        let chains = [
            line(Point2::new(1.6, -1e-4), Point2::new(below, -1e-4)),
            line(Point2::new(above, -1e-4), Point2::new(4.7, -1e-4)),
            line(Point2::new(4.7, 0.0), Point2::new(1.6, 0.0)),
        ];
        let rays = Rays {
            chains: &chains,
            joints: &[],
            corners: &[],
            periods: [Some(2.0 * PI), None],
            tree: None,
            tested: &Cell::new(0),
            pinch: &Apart,
        };
        let from = Point2::new(PI, -2e-4);
        assert_eq!(rays.first_crossing(from, Point2::new(PI, 0.0)), None);
        // Aimed off the joint, it crosses the near pcurve first: below it,
        // the point is on its right.
        assert_eq!(
            rays.first_crossing(from, Point2::new(PI - 0.5, 0.0)),
            Some(false)
        );
    }
    /// #322: a healed loop whose pcurves meet a few millionths apart in
    /// the parameter plane (within its edges' tolerances), and a ray from
    /// outside along the line of one of them, which slips between their
    /// ends and meets the near pcurve from the face's side: a gap the ray
    /// passes through settles nothing.
    #[test]
    fn a_ray_through_a_gap_between_pcurves_settles_nothing() {
        let line = |a: Point2, b: Point2| {
            let l = Line2::through(a, b).unwrap();
            Chain2::new(&Curve2::Line2(l), 0.0, a.distance(b))
        };
        // Counterclockwise, the bottom ending 5e-6 below the right side's
        // start.
        let chains = [
            line(Point2::new(1.0, 0.0), Point2::new(2.0, 0.0)),
            line(Point2::new(2.0, 5e-6), Point2::new(2.0, 1.0)),
            line(Point2::new(2.0, 1.0), Point2::new(1.0, 1.0)),
            line(Point2::new(1.0, 1.0), Point2::new(1.0, 0.0)),
        ];
        let from = Point2::new(5.0, 2.5e-6);
        let target = Point2::new(1.5, 0.0);
        let open = Rays {
            chains: &chains,
            joints: &[],
            corners: &[],
            periods: [None, None],
            tree: None,
            tested: &Cell::new(0),
            pinch: &Apart,
        };
        // Through the gap, it meets the bottom from above: read inside.
        assert_eq!(open.first_crossing(from, target), Some(true));
        let joints = closing(&chains, [None, None]);
        assert_eq!(joints.len(), 1);
        let rays = Rays {
            chains: &chains,
            joints: &joints,
            corners: &[],
            periods: [None, None],
            tree: None,
            tested: &Cell::new(0),
            pinch: &Apart,
        };
        assert_eq!(rays.first_crossing(from, target), None);
        // Aimed at the right side's middle, it crosses it from outside.
        assert_eq!(
            rays.first_crossing(from, Point2::new(2.0, 0.5)),
            Some(false)
        );
    }

    /// #1031: a tolerant loop whose pcurves fold at a corner, within its
    /// vertex's tube: the bottom runs on 1e-6 past where the right side,
    /// starting 5e-7 below it, crosses its line. A ray from outside along
    /// the bottom meets the gap closing the corner first, from the face's
    /// side: inside a tolerant corner a crossing settles nothing.
    #[test]
    fn a_ray_through_a_folded_tolerant_corner_settles_nothing() {
        let line = |a: Point2, b: Point2| {
            let l = Line2::through(a, b).unwrap();
            Chain2::new(&Curve2::Line2(l), 0.0, a.distance(b))
        };
        // Counterclockwise, then the gaps as `loops` adds them.
        let mut chains = vec![
            line(Point2::new(0.0, 0.0), Point2::new(2.0 + 1e-6, 0.0)),
            line(Point2::new(2.0, -5e-7), Point2::new(2.0, 1.0)),
            line(Point2::new(2.0, 1.0), Point2::new(0.0, 1.0)),
            line(Point2::new(0.0, 1.0), Point2::new(0.0, 0.0)),
        ];
        let gaps = closing(&chains, [None, None]);
        assert_eq!(gaps.len(), 1);
        chains.extend(gaps);
        let from = Point2::new(5.0, -1e-7);
        let target = Point2::new(1.0, -1e-7);
        let open = Rays {
            chains: &chains,
            joints: &[],
            corners: &[],
            periods: [None, None],
            tree: None,
            tested: &Cell::new(0),
            pinch: &Apart,
        };
        // Through the fold, it meets the gap from the face's side: read
        // inside.
        assert_eq!(open.first_crossing(from, target), Some(true));
        let corner = Corner {
            end: Point2::new(2.0 + 1e-6, 0.0),
            start: Point2::new(2.0, -5e-7),
            form: [1.0, 0.0, 1.0],
            tol2: 2e-6 * 2e-6,
        };
        assert!(corner.holds(Point2::new(2.0 + 8e-7, -1e-7), [None, None]));
        assert!(!corner.holds(from, [None, None]));
        let rays = Rays {
            chains: &chains,
            joints: &[],
            corners: &[corner],
            periods: [None, None],
            tree: None,
            tested: &Cell::new(0),
            pinch: &Apart,
        };
        assert_eq!(rays.first_crossing(from, target), None);
        // Aimed at the right side's middle, it crosses it from outside.
        assert_eq!(
            rays.first_crossing(from, Point2::new(2.0, 0.5)),
            Some(false)
        );
    }

    /// #1345: a tolerant corner's tube is the vertex's tolerance as the
    /// surface stretches each direction. On a cylinder of radius 0.05
    /// (angle and length), a corner of tolerance 0.005 reaches 0.1
    /// radians round but only 0.005 along the axis. The least stretch
    /// taken in every direction made it 0.1 along the axis too, across
    /// the whole of a face 0.04 high, and no ray from outside it settled.
    #[test]
    fn a_tolerant_corner_reaches_as_the_surface_stretches() {
        use crate::geom::{Cylinder, Frame, Surface};
        let cyl = Surface::Cylinder(Cylinder::new(Frame::WORLD, 0.05).unwrap());
        let periods = [Some(2.0 * PI), None];
        let at = |u: f64, v: f64| Corner::new(&cyl, Point2::new(u, v), Point2::new(u, v), 0.005);
        let c = at(0.0, 0.0).unwrap();
        // Round: 0.005 / 0.05 radians, whole turns aside.
        assert!(c.holds(Point2::new(0.09, 0.0), periods));
        assert!(!c.holds(Point2::new(0.11, 0.0), periods));
        assert!(c.holds(Point2::new(2.0 * PI - 0.09, 0.0), periods));
        // Along the axis: 0.005.
        assert!(c.holds(Point2::new(0.0, 0.0049), periods));
        assert!(!c.holds(Point2::new(0.0, 0.0051), periods));
        // Both ways at once: (0.07 · 0.05)² + 0.004² is 0.0053², out.
        assert!(!c.holds(Point2::new(0.07, 0.004), periods));

        // A face 0.4 radians wide and 0.04 high, counterclockwise, with a
        // corner at each vertex.
        let line = |a: Point2, b: Point2| {
            let l = Line2::through(a, b).unwrap();
            Chain2::new(&Curve2::Line2(l), 0.0, a.distance(b))
        };
        let p = [
            Point2::new(1.0, 0.0),
            Point2::new(1.4, 0.0),
            Point2::new(1.4, 0.04),
            Point2::new(1.0, 0.04),
        ];
        let chains: Vec<Chain2> = (0..4).map(|k| line(p[k], p[(k + 1) % 4])).collect();
        let corners: Vec<Corner> = p.iter().map(|q| at(q.x, q.y).unwrap()).collect();
        let rays = Rays {
            chains: &chains,
            joints: &[],
            corners: &corners,
            periods,
            tree: None,
            tested: &Cell::new(0),
            pinch: &Apart,
        };
        // From outside on the bottom's line, aimed at the middle: it
        // crosses the right side from outside 0.017 up, clear of both
        // corners there, as it would with no corners.
        let from = Point2::new(2.5, 0.0);
        let middle = Point2::new(1.2, 0.02);
        assert_eq!(rays.first_crossing(from, middle), Some(false));
        let bare = Rays {
            chains: &chains,
            joints: &[],
            corners: &[],
            periods,
            tree: None,
            tested: &Cell::new(0),
            pinch: &Apart,
        };
        assert_eq!(bare.first_crossing(from, middle), Some(false));
    }

    /// `FaceIndex` against `point_in_face_near` (plan 17.C): every face
    /// of a plate drilled with 100 bores (its top face has 101 loops), at
    /// seeded points of its parameter box and on and a hair off its
    /// edges, with no slack and with some: the same `Place` every time.
    #[test]
    fn rays_beside_pieces_place_as_exactly_as_ever() {
        // #2066 (ryukei 36.B): pieces wholly to one side of a ray are
        // skipped before root isolation. A plate's face with 25 holes,
        // placed on a grid against its exact answer (inside the square,
        // outside every hole), away from a band about each boundary.
        use crate::boolean::{BooleanOp, Tool, ToolKey, boolean};
        use crate::geom::{Rigid, Surface, Vector3};
        use crate::name::OpKey;
        use crate::primitive;
        let block = primitive::block(OpKey(1), 5.0, 5.0, 0.5, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let rod = primitive::cylinder(OpKey(2), 0.3, 1.0, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let centres: Vec<(f64, f64)> = (0..25)
            .map(|k| ((k % 5) as f64 + 0.5, (k / 5) as f64 + 0.5))
            .collect();
        let tools: Vec<Tool> = centres
            .iter()
            .enumerate()
            .map(|(i, &(x, y))| Tool {
                key: ToolKey(i as u128 + 1),
                body: &rod,
                place: Rigid::translation(Vector3::new(x, y, -0.25)),
            })
            .collect();
        let plate = boolean(OpKey(3), BooleanOp::Subtract, &block, &tools)
            .unwrap()
            .0;
        let top = plate
            .faces()
            .find(|&f| {
                let s = &plate.surfaces[plate.faces[f].surface];
                matches!(s, Surface::Plane(_)) && plate.face_loops(f).count() == 26 && {
                    let p = s.point(0.0, 0.0);
                    (p.z - 0.5).abs() < 1e-9
                }
            })
            .expect("the plate's top face");
        let surface = &plate.surfaces[plate.faces[top].surface];
        let mut placed = 0;
        for i in 0..100 {
            for j in 0..100 {
                let (x, y) = (-0.2 + 5.4 * i as f64 / 99.0, -0.2 + 5.4 * j as f64 / 99.0);
                let edge = x.min(y).min(5.0 - x).min(5.0 - y);
                let hole = centres
                    .iter()
                    .map(|&(cx, cy)| {
                        let (dx, dy) = (x - cx, y - cy);
                        crate::math::sqrt(dx * dx + dy * dy) - 0.3
                    })
                    .fold(f64::INFINITY, f64::min);
                if edge.abs() < 1e-6 || hole.abs() < 1e-6 {
                    continue;
                }
                let want = if edge > 0.0 && hole > 0.0 {
                    Place::Inside
                } else {
                    Place::Outside
                };
                let (u, v) = surface.project(crate::geom::Point3::new(x, y, 0.5)).param;
                let uv = Point2::new(u, v);
                assert_eq!(point_in_face(&plate, top, uv).unwrap(), want, "({x}, {y})");
                placed += 1;
            }
        }
        assert!(placed > 9_900, "{placed}");
    }

    /// [`to_one_side`]'s proof held to exact arithmetic (ryukei 38.E):
    /// boxes whose nearest corner is a given number of `u M` from a line,
    /// on either side, along the line and next to its point, at sizes
    /// from far below a nanometre to the size box and in seeded directions. Where
    /// it settles, every corner is strictly to one side by its exact
    /// sign; it settles past the margin and not within it.
    #[test]
    fn the_side_filter_agrees_with_exact_signs() {
        use crate::predicates::Fixed;
        const U: f64 = 1.0 / (1u64 << 53) as f64;
        let sign = |q: Vector2, p: Point2, n: Vector2| {
            let f = Fixed::from_f64;
            let along = |q: f64, p: f64, n: f64| f(q).sub(&f(p)).mul(&f(n));
            along(q.x, p.x, n.x).add(&along(q.y, p.y, n.y)).signum()
        };
        let mut rng = ryukei_testkit::Lcg::new(0x38e1);
        let (mut settled, mut left) = (0, 0);
        for size in [1e-115, 1e-9, 1e-3, 1.0, 500.0] {
            for _ in 0..40 {
                let turn = rng.next_f64(0.0, 2.0 * PI);
                let d = Vector2::new(crate::math::cos(turn), crate::math::sin(turn));
                let d = d / d.length();
                let n = Vector2::new(-d.y, d.x);
                let p = Point2::new(
                    size * rng.next_f64(-1.0, 1.0),
                    size * rng.next_f64(-1.0, 1.0),
                );
                for off in [0.0, 1.0, 24.0, 26.0, 700.0, 899.0, 901.0, 1100.0, 2000.0] {
                    for side in [-1.0, 1.0] {
                        for along in [0.0, 0.3 * size] {
                            let wide = size * rng.next_f64(0.0, 0.5);
                            // The corner nearest the line, and the box
                            // away from it.
                            let near = p.to_vector() + d * along + n * (side * off * U * size);
                            let far = near
                                + Vector2::new(
                                    wide * (side * n.x).signum(),
                                    wide * (side * n.y).signum(),
                                );
                            let lo = Vector2::new(near.x.min(far.x), near.y.min(far.y));
                            let hi = Vector2::new(near.x.max(far.x), near.y.max(far.y));
                            let most = [lo.x, lo.y, hi.x, hi.y, p.x, p.y]
                                .iter()
                                .fold(0.0f64, |m, x| m.max(x.abs()));
                            let got = to_one_side(lo, hi, p, n);
                            if got {
                                settled += 1;
                                for q in
                                    [lo, hi, Vector2::new(lo.x, hi.y), Vector2::new(hi.x, lo.y)]
                                {
                                    assert_eq!(sign(q, p, n), side, "{size} {off} {side} {along}");
                                }
                            } else {
                                left += 1;
                            }
                            // Beside `p` the corner's distance is known to
                            // an ulp: it settles past the margin, not in it.
                            if along == 0.0 {
                                let gap = (near - p.to_vector()).dot(n).abs() / (U * most);
                                assert!(!got || gap > 870.0, "{size} {off}: {gap}");
                                assert!(got || gap < 930.0, "{size} {off}: {gap}");
                            }
                        }
                    }
                }
            }
        }
        assert!(
            settled > 500 && left > 500,
            "{settled} settled, {left} left"
        );
        // Below the least size it never settles.
        let tiny = SIDE_LEAST * 0.5;
        assert!(!to_one_side(
            Vector2::new(tiny * 0.5, 0.0),
            Vector2::new(tiny, 0.0),
            Point2::ORIGIN,
            Vector2::new(1.0, 0.0),
        ));
    }

    #[test]
    fn a_face_index_places_as_point_in_face() {
        use crate::boolean::{BooleanOp, Tool, ToolKey, boolean};
        use crate::geom::{Rigid, Vector3};
        use crate::name::OpKey;
        use crate::primitive;
        let block = primitive::block(OpKey(1), 10.0, 10.0, 0.5, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let rod = primitive::cylinder(OpKey(2), 0.3, 1.0, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let places: Vec<Rigid> = (0..100)
            .map(|k| {
                Rigid::translation(Vector3::new(
                    (k % 10) as f64 + 0.5,
                    (k / 10) as f64 + 0.5,
                    -0.25,
                ))
            })
            .collect();
        let tools: Vec<Tool> = places
            .iter()
            .enumerate()
            .map(|(i, p)| Tool {
                key: ToolKey(i as u128 + 1),
                body: &rod,
                place: *p,
            })
            .collect();
        let plate = boolean(OpKey(3), BooleanOp::Subtract, &block, &tools)
            .unwrap()
            .0;
        let mut seed = 0x17c6u64;
        let mut r = || {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        let mut tried = 0;
        for f in plate.faces() {
            let index = FaceIndex::new(&plate, f);
            let rect = crate::intersect::face_rect(&plate, f).unwrap();
            let surface = &plate.surfaces[plate.faces[f].surface];
            let mut uvs: Vec<Point2> = (0..200)
                .map(|_| {
                    Point2::new(
                        rect[0][0] + (rect[0][1] - rect[0][0]) * r(),
                        rect[1][0] + (rect[1][1] - rect[1][0]) * r(),
                    )
                })
                .collect();
            for l in plate.face_loops(f) {
                for fin in plate.loop_fins(l) {
                    let e = &plate.edges[plate.fins[fin].edge];
                    let c = &plate.curves[e.curve];
                    let t = e.interval[0] + (e.interval[1] - e.interval[0]) * r();
                    let (u, v) = surface.project(c.point(t)).param;
                    uvs.push(Point2::new(u, v));
                    uvs.push(Point2::new(u + 1e-9, v - 1e-9));
                }
            }
            for uv in uvs {
                assert_eq!(
                    index.is_outside(&plate, uv, &Cell::new(0)),
                    index.place(&plate, uv, 0.0) == Ok(Place::Outside),
                    "face {f:?} at {uv:?}"
                );
                for slack in [0.0, 1e-7] {
                    tried += 1;
                    assert_eq!(
                        index.place(&plate, uv, slack),
                        point_in_face_near(&plate, f, uv, slack),
                        "face {f:?} at {uv:?}, slack {slack}"
                    );
                }
            }
        }
        assert!(tried > 1000, "{tried}");
    }
}
