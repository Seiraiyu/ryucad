//! The self-intersection check beside given edges of a body (#2344).
//!
//! A section curve the samples along it missed is often a sliver, where a
//! box's edge only just reaches a cone. The steps after can join the cut it
//! belongs to a few tens of nanometres wrong, at the sliver or elsewhere
//! along the cut, and the body they make passes [`super::check`]: a flat
//! face's outline crosses itself, or two flat faces cross. So a boolean
//! looks at what lies beside the edges of a cut with such a curve, and
//! refuses on a fault:
//!
//! - each flat face reaching such an edge's box (it may only touch the
//!   edge's end): its outline may meet itself only at the vertices its
//!   edges share ([`outline_crosses`]), which no pair of faces shows
//!   (#2353);
//! - each pair of faces, one beside such an edge and the other reaching
//!   that edge's box: as [`super::check_intersections`] checks them.
//!
//! Faces are paired by boxes of their edges' own stretches, not of the
//! whole circles arcs lie on ([`super::super::intersect::face_box`]), and
//! faces sharing an edge are intersected over those boxes' overlap: with
//! the wide boxes each flat floor of a hundred pockets round a cone met
//! every other pocket.

use super::Fault;
use super::intersect::{pair, pair_over, slack};
use crate::geom::chain2::Chain2;
use crate::geom::intersect2::{Meet2, crossings_in};
use crate::geom::{Box3, Curve2, Point2, Surface, Vector2};
use crate::intersect::broad::BoxTree;
use crate::intersect::face_box;
use crate::tol::{LINEAR_RESOLUTION, TOUCH_TOLERANCE};
use crate::topo::{Body, EdgeId, FaceId, VertexId};
use crate::work::Meter;
use std::collections::BTreeSet;

/// The operands' faces an edge bounded with the curve, ends and tolerances
/// it has now, each by its operand's index: none for an edge the boolean
/// made or changed in any way. Two edges with such a face in common met
/// each other before the boolean as they do after it, so how they meet is
/// none of its making (#2803).
pub(crate) type Had<'a> = dyn Fn(EdgeId) -> Vec<(usize, FaceId)> + Sync + 'a;

/// The first two faces found at fault beside `edges` (see the module), or
/// that can't be checked. For a body that passes
/// [`super::check_topology`]. An outline that only comes within its
/// tolerance of itself is a fault where `strict`, and so is a pair found
/// crossing near `edges` alone; otherwise, what the whole check finds. A
/// halted meter answers a fault: its caller is refused either way.
pub(crate) fn first_fault_beside(
    body: &Body,
    edges: &[EdgeId],
    strict: bool,
    had: &Had,
    m: &Meter,
) -> Option<(FaceId, FaceId)> {
    let beside: Vec<(EdgeId, Vec<FaceId>)> =
        edges.iter().map(|&e| (e, faces_of(body, e))).collect();
    let faces: Vec<FaceId> = body.faces().collect();
    let boxes: Vec<Box3> = faces.iter().map(|&f| own_box(body, f)).collect();
    let reach = |e: EdgeId| edge_box(body, e).grow(TOUCH_TOLERANCE);
    let near = BoxTree::new(
        beside
            .iter()
            .enumerate()
            .map(|(i, &(e, _))| (reach(e), i))
            .collect(),
    )
    .pairs_with(&BoxTree::new(boxes.iter().copied().zip(0..).collect()));
    let flat: BTreeSet<FaceId> = near
        .iter()
        .map(|&(_, j)| faces[j])
        .filter(|&f| matches!(body.surfaces[body.faces[f].surface], Surface::Plane(_)))
        .collect();
    let outline = first_crossed(body, &flat, m, |m, f| {
        if strict {
            outline_crosses(body, f, true, had, m)
        } else {
            outline_passes_through(body, f, m).map(|[_, e]| e)
        }
    });
    if outline.is_some() {
        return outline;
    }
    let index = |f: FaceId| faces.binary_search(&f).ok();
    let pairs: BTreeSet<(usize, usize)> = near
        .into_iter()
        .flat_map(|(i, j)| {
            beside[i]
                .1
                .iter()
                .filter_map(|&f| index(f))
                .filter(move |&k| k != j)
                .map(move |k| (k.min(j), k.max(j)))
                .collect::<Vec<_>>()
        })
        .collect();
    let pairs: Vec<(usize, usize)> = pairs
        .into_iter()
        .filter(|&(i, j)| boxes[i].intersects(&boxes[j]))
        .collect();
    let check = |m: &Meter, i: usize, j: usize| {
        let region = common(&boxes[i], &boxes[j]);
        match pair_over(body, faces[i], faces[j], &region, m) {
            // Cut short by the region, a curve at a touch may look a
            // crossing where the whole check sees none (#2939).
            Some(verdict) if strict || verdict.is_none() => verdict,
            _ => pair(body, faces[i], faces[j], m),
        }
    };
    let fault = m
        .par_map(&pairs, |m, &(i, j)| check(m, i, j))
        .into_iter()
        .flatten()
        .next()?;
    match fault {
        Fault::FacesCross { a, b } | Fault::FacesOverlap { a, b } | Fault::CannotCheck { a, b } => {
            Some((a, b))
        }
        // `pair` answers no other.
        _ => Some((faces[0], faces[0])),
    }
}

/// The first flat face with an edge in `edges` whose outline meets itself
/// off its edges' shared vertices ([`outline_crosses`], pinches let be),
/// and the face over the edge it meets at.
pub(crate) fn first_outline_fault(
    body: &Body,
    edges: &[EdgeId],
    had: &Had,
    m: &Meter,
) -> Option<(FaceId, FaceId)> {
    let flat = edges
        .iter()
        .flat_map(|&e| faces_of(body, e))
        .filter(|&f| matches!(body.surfaces[body.faces[f].surface], Surface::Plane(_)))
        .collect();
    first_crossed(body, &flat, m, |m, f| {
        outline_crosses(body, f, false, had, m)
    })
}

/// The first of the flat faces `flat` whose outline crosses itself at an
/// edge, as `crossed` has it, and the face over that edge.
fn first_crossed(
    body: &Body,
    flat: &BTreeSet<FaceId>,
    m: &Meter,
    crossed: impl Fn(&Meter, FaceId) -> Option<EdgeId> + Sync,
) -> Option<(FaceId, FaceId)> {
    let flat: Vec<FaceId> = flat.iter().copied().collect();
    let (f, e) = m
        .par_map(&flat, |m, &f| crossed(m, f).map(|e| (f, e)))
        .into_iter()
        .flatten()
        .next()?;
    let other = faces_of(body, e).into_iter().find(|&g| g != f);
    Some((f, other.unwrap_or(f)))
}

/// The faces with a fin of `e`.
fn faces_of(body: &Body, e: EdgeId) -> Vec<FaceId> {
    let mut out: Vec<FaceId> = body
        .edge_fins(e)
        .map(|fin| body.loops[body.fins[fin].loop_].face)
        .collect();
    out.sort();
    out.dedup();
    out
}

/// What boxes `a` and `b`, which overlap, share.
fn common(a: &Box3, b: &Box3) -> Box3 {
    Box3::new(a.min().max(b.min()), a.max().min(b.max()))
}

/// A box holding an edge's own stretch of its curve and its tube.
fn edge_box(body: &Body, e: EdgeId) -> Box3 {
    let edge = &body.edges[e];
    body.curves[edge.curve]
        .piece_bounds(edge.interval)
        .grow(edge.tolerance.get())
}

/// A box holding a face, grown by its tolerance: a flat face lies within
/// its boundary's boxes, any other in [`face_box`].
fn own_box(body: &Body, f: FaceId) -> Box3 {
    let flat = matches!(body.surfaces[body.faces[f].surface], Surface::Plane(_));
    let of_edges = body
        .face_loops(f)
        .flat_map(|l| body.loop_fins(l))
        .map(|fin| edge_box(body, body.fins[fin].edge))
        .reduce(|a, b| a.union(&b));
    match of_edges {
        Some(b) if flat => b,
        _ => face_box(body, f),
    }
    .grow(slack(body, f))
}

/// An edge of a flat face as the outline test takes it: its curve in the
/// face's plane.
struct Side {
    edge: EdgeId,
    curve: Curve2,
    range: [f64; 2],
    bounds: Box3,
}

impl Side {
    /// The parameters of its end at `v` and of its other end.
    fn from(&self, body: &Body, v: VertexId) -> [f64; 2] {
        let [t0, t1] = self.range;
        if body.edges[self.edge].start == v {
            [t0, t1]
        } else {
            [t1, t0]
        }
    }
}

/// An edge of the flat face `f` that meets another of its edges anywhere
/// but at a vertex they share, past their tolerances, or that can't be
/// told; `None` where there is none.
///
/// Edges running within their tolerances of each other from a vertex they
/// share are sound: they part where they part. Edges that part there and
/// come back to touch are not, however little they part (an arc tangent to
/// a side a micrometre from their corner): the piece of the face between
/// is pinched off, and no mesh finer or coarser than it can be sure of it.
/// `pinches` asks for that too: without it, edges within their tolerances
/// of each other all the way from the vertex are sound however they turn.
///
/// Two edges an operand's face had as they are ([`Had`]) are held only to
/// passing through each other ([`outline_passes_through`]): a cut made
/// elsewhere in a large face isn't refused for a pair of its edges that
/// can't be told, or that only come within tolerance of each other (#2803).
pub(crate) fn outline_crosses(
    body: &Body,
    f: FaceId,
    pinches: bool,
    had: &Had,
    m: &Meter,
) -> Option<EdgeId> {
    let sides = match sides(body, f) {
        Ok(sides) => sides,
        Err(e) => return Some(e),
    };
    near(&sides)
        .find(|&(a, b)| {
            let was = had(a.edge);
            if had(b.edge).iter().any(|f| was.contains(f)) {
                pass_through(body, f, (a, b), m)
            } else {
                sides_meet(body, f, (a, b), pinches, m).is_some()
            }
        })
        .map(|(_, b)| b.edge)
}

/// The edges of the flat face `f` in its plane, or one with no curve there.
fn sides(body: &Body, f: FaceId) -> Result<Vec<Side>, EdgeId> {
    let surface = &body.surfaces[body.faces[f].surface];
    let fins: Vec<_> = body.face_loops(f).flat_map(|l| body.loop_fins(l)).collect();
    let mut sides = Vec::with_capacity(fins.len());
    for fin in fins {
        let fin = &body.fins[fin];
        let e = &body.edges[fin.edge];
        let (curve, map) = match fin.pcurve {
            Some(p) => (body.curves2[p.curve].clone(), p.map),
            None => {
                let curve = &body.curves[e.curve];
                match crate::pcurve::exact(surface, curve, e.interval, e.tolerance.get()) {
                    Some(p) => p,
                    None => return Err(fin.edge),
                }
            }
        };
        sides.push(Side {
            edge: fin.edge,
            curve,
            range: e.interval.map(|t| map[0] + map[1] * t),
            bounds: edge_box(body, fin.edge).grow(LINEAR_RESOLUTION),
        });
    }
    Ok(sides)
}

/// The pairs of different edges whose boxes meet.
fn near(sides: &[Side]) -> impl Iterator<Item = (&Side, &Side)> {
    let boxes = sides.iter().map(|s| s.bounds).zip(0..).collect();
    BoxTree::new(boxes)
        .self_pairs()
        .into_iter()
        .map(|(i, j)| (&sides[i], &sides[j]))
        .filter(|(a, b)| a.edge != b.edge)
}

/// The first two edges of the flat face `f` found to pass through each
/// other: they meet as [`outline_crosses`] has it, `pinches` off, and at a
/// meeting each goes from beyond the other's tolerance on one side of it to
/// beyond it on the other. So an outline that only comes within its
/// tolerance of itself (a neck or an edge shorter than that) isn't one, nor
/// is a touch, nor a pair that can't be told. An outline that passes over
/// itself just at one of its vertices, neither edge there going past, isn't
/// found either.
pub(crate) fn outline_passes_through(body: &Body, f: FaceId, m: &Meter) -> Option<[EdgeId; 2]> {
    let sides = sides(body, f).ok()?;
    near(&sides)
        .find(|&pair| pass_through(body, f, pair, m))
        .map(|(a, b)| [a.edge, b.edge])
}

/// [`outline_passes_through`] for two edges.
fn pass_through(body: &Body, f: FaceId, (a, b): (&Side, &Side), m: &Meter) -> bool {
    let Some(Wrong::At(meets)) = sides_meet(body, f, (a, b), false, m) else {
        return false;
    };
    let apart = [a, b].map(|s| body.edges[s.edge].tolerance.get());
    let apart = apart[0] + apart[1];
    meets.iter().any(|meet| {
        let [ta, tb] = match *meet {
            Meet2::Point { ta, tb, .. } => [[ta; 2], [tb; 2]],
            Meet2::Overlap { ta, tb } => [ta, tb],
        };
        goes_through((a, ta), b, apart) && goes_through((b, tb), a, apart)
    })
}

/// Whether `a`, followed both ways from the stretch `at` where it meets
/// `b`, first gets further than `apart` from `b` beside it, not past one of
/// its ends, and on its two sides.
fn goes_through((a, at): (&Side, [f64; 2]), b: &Side, apart: f64) -> bool {
    let sorted = |[t0, t1]: [f64; 2]| [t0.min(t1), t0.max(t1)];
    let ([lo, hi], [r0, r1]) = (sorted(at), sorted(a.range));
    let side = |from: f64, end: f64| {
        let mut part = SHORTEST;
        loop {
            let p = a.curve.point(from + (end - from) * part);
            let (foot, inside) = foot_on(b, p);
            let off = p - b.curve.point(foot);
            if off.length() > apart {
                let along = b.curve.tangent(foot).unwrap_or(Vector2::ZERO);
                return inside.then_some(along.x * off.y - along.y * off.x);
            }
            if part >= 1.0 {
                return None;
            }
            part = (part * LONGER).min(1.0);
        }
    };
    matches!((side(lo, r0), side(hi, r1)), (Some(s), Some(t)) if s * t < 0.0)
}

/// The first step of [`goes_through`], as a part of the edge left, and
/// what each next one grows by.
const SHORTEST: f64 = 1e-12;
const LONGER: f64 = 1.25;

/// The parameter of `b` nearest `p`, and whether it is short of its ends.
fn foot_on(b: &Side, p: Point2) -> (f64, bool) {
    let [r0, r1] = [b.range[0].min(b.range[1]), b.range[0].max(b.range[1])];
    let mut t = b.curve.project(p).param;
    if let Some(turn) = b.curve.period() {
        t -= turn * ((t - (r0 + r1) / 2.0) / turn).round();
    }
    if r0 < t && t < r1 {
        return (t, true);
    }
    let far = |t: f64| (b.curve.point(t) - p).length();
    (if far(r0) <= far(r1) { r0 } else { r1 }, false)
}

/// Where two edges of an outline fail [`sides_meet`]: at a vertex they
/// share, where these stretches meet, or it can't be told.
enum Wrong {
    Pinched,
    At(Vec<Meet2>),
    Unsure,
}

/// Where two edges of the flat face `f` meet off the vertices they share,
/// `None` where they don't: see [`outline_crosses`].
fn sides_meet(
    body: &Body,
    f: FaceId,
    (a, b): (&Side, &Side),
    pinches: bool,
    m: &Meter,
) -> Option<Wrong> {
    let (x, y) = (&body.edges[a.edge], &body.edges[b.edge]);
    let mut shared: Vec<VertexId> = [x.start, x.end]
        .into_iter()
        .filter(|v| [y.start, y.end].contains(v))
        .collect();
    shared.dedup();
    let tol = x.tolerance.get().max(y.tolerance.get());
    if pinches && shared.iter().any(|&v| pinched(body, v, a, b, tol)) {
        return Some(Wrong::Pinched);
    }
    if let [v] = shared[..]
        && [(a, b), (b, a)]
            .into_iter()
            .any(|(a, b)| leaves((&a.curve, a.from(body, v)), (&b.curve, b.range), tol))
    {
        return None;
    }
    if [(a, b), (b, a)]
        .into_iter()
        .any(|pair| kept_apart(body, f, &shared, pair, tol))
    {
        return None;
    }
    let meets = crossings_in((&a.curve, a.range), (&b.curve, b.range), tol, m).or_else(|| {
        // Edges tangent where they leave a vertex they share are too close
        // there to be told: that stretch is `pinched`'s to settle, and the
        // rest of `a`, from where they have parted, is met alone.
        let rest = shared.iter().fold(a.range, |r, &v| {
            let start = usize::from(x.start != v);
            match parting(body, v, a, b, tol) {
                Some(t) if start == 0 => [t, r[1]],
                Some(t) => [r[0], t],
                None => r,
            }
        });
        let ahead = (rest[1] - rest[0]) * (a.range[1] - a.range[0]) > 0.0;
        (ahead && rest != a.range)
            .then(|| crossings_in((&a.curve, rest), (&b.curve, b.range), tol, m))
            .flatten()
    });
    let Some(meets) = meets else {
        return Some(Wrong::Unsure);
    };
    let surface = &body.surfaces[body.faces[f].surface];
    let at = |t: f64| {
        let p = a.curve.point(t);
        surface.point(p.x, p.y)
    };
    // The nearest shared vertex to `a` at `t`: how far, its reach, and
    // `a`'s parameter there.
    let nearest = |t: f64| {
        shared
            .iter()
            .map(|&v| {
                let v_ = &body.vertices[v];
                let reach = v_.tolerance.get().max(2.0 * LINEAR_RESOLUTION);
                (v_.point.distance(at(t)), reach, a.from(body, v)[0])
            })
            .min_by(|p, q| p.0.total_cmp(&q.0))
    };
    // Whether the edges turn from one side of each other to the other
    // between two parameters of `a`.
    let turns = |t0: f64, t1: f64| {
        let (s0, s1) = (sine(a, b, t0, 1.0), sine(a, b, t1, 1.0));
        pinches && s0 * s1 < 0.0 && s0.abs().min(s1.abs()) > TURN
    };
    let other = &body.curves[y.curve];
    let mut wrong = meets;
    wrong.retain(|meet| match *meet {
        Meet2::Point { ta, .. } => match nearest(ta) {
            None => true,
            Some((d, reach, _)) if d <= reach => false,
            Some((_, _, tv)) => {
                // Harmless where the edges run together all the way from
                // the vertex to here.
                let far = (1..8)
                    .map(|k| other.distance(at(tv + (ta - tv) * f64::from(k) / 8.0)))
                    .fold(0.0, f64::max);
                let [r0, r1] = [a.range[0].min(a.range[1]), a.range[0].max(a.range[1])];
                far > PARTED * tol || turns(tv, (2.0 * ta - tv).clamp(r0, r1))
            }
        },
        Meet2::Overlap { ta, .. } => {
            let from_vertex = ta
                .into_iter()
                .filter_map(nearest)
                .any(|(d, reach, _)| d <= reach);
            !from_vertex || turns(ta[0], ta[1])
        }
    });
    (!wrong.is_empty()).then_some(Wrong::At(wrong))
}

/// Edges further apart than this many tolerances have parted.
const PARTED: f64 = 4.0;

/// The least sine between edges that lie clearly to one side of each
/// other, not along each other to rounding.
const TURN: f64 = 1e-6;

/// Whether `a`, a line or a conic's arc run from its first parameter,
/// leaves the line `b` at the vertex they share there, and ends on the side it left to, clear of the line: a
/// line meets either twice at most and the vertex is one of the two, so there is
/// no other. Most of a cone cut's outlines are settled by it, without a
/// search.
fn leaves((a, [t0, t1]): (&Curve2, [f64; 2]), (b, line): (&Curve2, [f64; 2]), tol: f64) -> bool {
    let conic = match a {
        Curve2::Line2(_) | Curve2::Circle2(_) | Curve2::Ellipse2(_) => true,
        Curve2::Nurbs2(n) => n.degree() == 2 && n.weights().len() == 3,
    };
    if !conic || !matches!(b, Curve2::Line2(_)) {
        return false;
    }
    let (Some(u), Some(d)) = (a.tangent(t0), b.tangent(line[0])) else {
        return false;
    };
    let side = |w: Vector2| (d.x * w.y - d.y * w.x) / d.length();
    let out = side(u) * (t1 - t0).signum() / u.length();
    let end = side(a.point(t1) - b.point(line[0]));
    out * end > 0.0 && out.abs() > LEAVES && end.abs() > PARTED * tol
}

/// Whether the straight edge `b` and the edge `a` are proven to meet only
/// at the vertices they share, by [`past_a_line`]: what the search can't
/// always tell of a cone cut beside its tip, a spline of several spans.
fn kept_apart(
    body: &Body,
    f: FaceId,
    shared: &[VertexId],
    (a, b): (&Side, &Side),
    tol: f64,
) -> bool {
    if !matches!(b.curve, Curve2::Line2(_)) || shared.is_empty() || a.range[0] == a.range[1] {
        return false;
    }
    let surface = &body.surfaces[body.faces[f].surface];
    // An end is excused only where it is the shared vertex.
    let is_there = |s: &Side, v: VertexId| {
        let p = s.curve.point(s.from(body, v)[0]);
        let reach = body.vertices[v].tolerance.get().max(tol);
        surface.point(p.x, p.y).distance(body.vertices[v].point) <= reach
    };
    if !shared.iter().all(|&v| is_there(a, v) && is_there(b, v)) {
        return false;
    }
    let excused = a
        .range
        .map(|t| shared.iter().any(|&v| a.from(body, v)[0] == t));
    let clear = shared
        .iter()
        .map(|&v| body.vertices[v].tolerance.get())
        .fold(tol, f64::max)
        * PARTED;
    let segment = b.from(body, shared[0]).map(|t| b.curve.point(t));
    past_a_line((&a.curve, a.range), excused, segment, clear)
}

/// Whether some line through a segment's first end has the segment on it or
/// on one side, and the curve more than `clear` past it on the other, but
/// for the ends of the curve that are `excused`, which leave the line at an
/// angle. With both excused they are the segment's two ends. A curve lies
/// in the hull of its control points where their weights are positive, so
/// they settle it for a spline of any number of spans.
fn past_a_line(
    (curve, range): (&Curve2, [f64; 2]),
    excused: [bool; 2],
    [near, far]: [Point2; 2],
    clear: f64,
) -> bool {
    let along = far - near;
    if along.length() <= clear {
        return false;
    }
    let along = along / along.length();
    let chain = Chain2::new(curve, range[0], range[1]);
    let points: Vec<_> = chain.pieces.iter().flat_map(|p| &p.pts).collect();
    let free = usize::from(excused[0])..points.len() - usize::from(excused[1]);
    let Some(free) = points.get(free).filter(|f| !f.is_empty()) else {
        return false;
    };
    if points.iter().any(|h| h.w <= 0.0) {
        return false;
    }
    let ahead = (range[1] - range[0]).signum();
    let past = |n: Vector2| {
        let leaves = |t: f64, way: f64| {
            let u = curve.tangent(t).unwrap_or(Vector2::ZERO);
            u.dot(n) * way > LEAVES * u.length()
        };
        free.iter().all(|h| (h.p - near.to_vector()).dot(n) > clear)
            && (!excused[0] || leaves(range[0], ahead))
            && (!excused[1] || leaves(range[1], -ahead))
    };
    let across = Vector2::new(-along.y, along.x);
    // Either side of the segment's own line, or behind it, across the end
    // they share if that is the only one.
    past(across) || past(-across) || (excused != [true, true] && past(-along))
}

/// The least sine between a line and a conic that leaves it: any less, and
/// they may run together within their tolerances.
const LEAVES: f64 = 1e-3;

/// The sine from `a`'s direction at `t` to `b`'s at its nearest point,
/// `b` run the way `sense` says (1 or -1).
fn sine(a: &Side, b: &Side, t: f64, sense: f64) -> f64 {
    let u = a.curve.tangent(t).unwrap_or(Vector2::ZERO);
    let foot = b.curve.project(a.curve.point(t));
    let w = b.curve.tangent(foot.param).unwrap_or(Vector2::ZERO);
    let size = (u.length() * w.length()).max(f64::MIN_POSITIVE);
    sense * (u.x * w.y - u.y * w.x) / size
}

/// Where along `a` two edges leaving the vertex `v` the same way have
/// parted, by more than twice their tolerance: found by stepping from the
/// vertex, doubling. `None` where they leave it different ways, or don't
/// part before one of them ends.
fn parting(body: &Body, v: VertexId, a: &Side, b: &Side, tol: f64) -> Option<f64> {
    let ([a0, a1], [b0, b1]) = (a.from(body, v), b.from(body, v));
    let along = |s: &Side, t: f64, d: f64| s.curve.tangent(t).unwrap_or(Vector2::ZERO) * d;
    let (ua, ub) = (
        along(a, a0, (a1 - a0).signum()),
        along(b, b0, (b1 - b0).signum()),
    );
    if ua.x * ub.x + ua.y * ub.y <= 0.0 {
        return None;
    }
    let start = a.curve.point(a0);
    let length = (b.curve.point(b1) - start).length();
    let mut part = FIRST_STEP;
    while part < 1.0 {
        let t = a0 + (a1 - a0) * part;
        let p = a.curve.point(t);
        if (p - start).length() > length {
            return None;
        }
        if b.curve.project(p).distance > 2.0 * tol {
            return Some(t);
        }
        part *= 2.0;
    }
    None
}

/// Whether two edges leaving the vertex `v` the same way close on each
/// other, touch and open again within their tolerance: by which side of
/// `b` the edge `a` turns to at the vertex and where they have parted
/// ([`parting`]).
fn pinched(body: &Body, v: VertexId, a: &Side, b: &Side, tol: f64) -> bool {
    let Some(t) = parting(body, v, a, b, tol) else {
        return false;
    };
    let ([a0, a1], [b0, b1]) = (a.from(body, v), b.from(body, v));
    let sense = (a1 - a0).signum() * (b1 - b0).signum();
    let (s0, s1) = (sine(a, b, a0, sense), sine(a, b, t, sense));
    let run = (a.curve.point(t) - a.curve.point(a0)).length();
    let gap = |t: f64| b.curve.project(a.curve.point(t)).distance;
    // Where the edges run alongside, their directions turning evenly
    // between.
    let at = s0.abs() / (s0.abs() + s1.abs()).max(f64::MIN_POSITIVE);
    s0 * s1 < 0.0
        && run * at > body.vertices[v].tolerance.get()
        && gap(a0 + (t - a0) * at) < gap(a0)
}

/// The first step [`parting`] takes from the vertex, as a part of the
/// edge.
const FIRST_STEP: f64 = 1e-9;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{Ellipse2, Frame2, KnotVector, Line2, NurbsCurve2, Point3};
    use crate::math;
    use crate::topo::Id;
    use ryukei_testkit::Lcg;

    /// An arc taken to leave a line for good meets it nowhere else by the
    /// search either, and most arcs that do so are found.
    #[test]
    fn an_arc_that_leaves_a_line_meets_it_only_there() {
        let (mut left, mut alone) = (0, 0);
        for seed in 0..600 {
            let mut g = Lcg::new(seed * 7919 + 13);
            let mut u = |lo: f64, hi: f64| g.next_f64(lo, hi);
            let (curve, range) = if seed % 2 == 0 {
                let frame = Frame2::new(
                    Point2::new(u(-1.0, 1.0), u(-1.0, 1.0)),
                    Vector2::new(1.0, 0.0),
                    false,
                );
                let e = Ellipse2::new(frame.unwrap(), u(1.0, 2.0), u(0.2, 0.9)).unwrap();
                let from = u(0.0, 6.0);
                (Curve2::Ellipse2(e), [from, from + u(-6.0, 6.0)])
            } else {
                let points = (0..3).map(|_| Point2::new(u(-1.0, 1.0), u(-1.0, 1.0)));
                let knots = KnotVector::clamped(2, &[0.0, 1.0], &[3, 3]).unwrap();
                let points = points.collect();
                let n = NurbsCurve2::new(knots, points, Some(vec![1.0, u(0.2, 4.0), 1.0]));
                (Curve2::Nurbs2(n.unwrap().into()), [0.0, 1.0])
            };
            let start = curve.point(range[0]);
            let turn = u(0.0, 6.3);
            let dir = Vector2::new(math::cos(turn), math::sin(turn));
            let line = Curve2::Line2(Line2::new(start, dir).unwrap());
            // Both ways along the line, so that no meeting is past its end.
            let run = [-10.0, 10.0];
            let tol = LINEAR_RESOLUTION;
            // unmetered: a test.
            let meets = crossings_in((&curve, range), (&line, run), tol, &Meter::free());
            let elsewhere = |m: &Meet2| match m {
                Meet2::Point { at, .. } => (*at - start.to_vector()).length() > 1e-4,
                Meet2::Overlap { .. } => true,
            };
            let only = meets.is_some_and(|m| !m.iter().any(elsewhere));
            let found = leaves((&curve, range), (&line, run), tol);
            assert!(!found || only, "seed {seed}");
            left += usize::from(found);
            alone += usize::from(only);
        }
        assert!(left > 100 && left * 10 > alone * 9, "{left} of {alone}");
    }

    /// A spline of several spans taken to keep past a segment but for the
    /// end they share meets it nowhere else: by the search, where it can
    /// tell, and by its points. One that comes back to it isn't taken.
    #[test]
    fn a_spline_past_a_line_meets_it_only_at_their_corner() {
        let (tol, clear) = (LINEAR_RESOLUTION, PARTED * LINEAR_RESOLUTION);
        let (mut found, mut told) = (0, 0);
        for seed in 0..600 {
            let mut g = Lcg::new(seed * 7919 + 29);
            let mut u = |lo: f64, hi: f64| g.next_f64(lo, hi);
            let size = if seed % 3 == 0 { 1.0 } else { 0.3 };
            let mut points = vec![Point2::new(0.0, 0.0)];
            points.extend((0..5).map(|_| Point2::new(u(-1.0, 1.0), u(-size, 1.0))));
            let mut weights = vec![1.0];
            weights.extend((0..5).map(|_| u(0.2, 4.0)));
            let knots = KnotVector::clamped(2, &[0.0, 0.3, 0.6, 1.0], &[3, 2, 1, 3]);
            let n = NurbsCurve2::new(knots.unwrap(), points.clone(), Some(weights));
            let curve = Curve2::Nurbs2(n.unwrap().into());
            let turn = u(0.0, 6.3);
            let far = Point2::new(3.0 * math::cos(turn), 3.0 * math::sin(turn));
            // Run either way.
            let (range, excused) = if seed % 2 == 0 {
                ([0.0, 1.0], [true, false])
            } else {
                ([1.0, 0.0], [false, true])
            };
            let near = points[0];
            if !past_a_line((&curve, range), excused, [near, far], clear) {
                continue;
            }
            found += 1;
            for k in 1..=200 {
                let p = curve.point(f64::from(k) / 200.0);
                let t = (p.to_vector().dot(far - near) / 9.0).clamp(0.0, 1.0);
                assert!(
                    (p - (near + (far - near) * t)).length() > tol,
                    "seed {seed}, {k}"
                );
            }
            let line = Curve2::Line2(Line2::through(near, far).unwrap());
            // unmetered: a test.
            let m = &Meter::free();
            if let Some(meets) = crossings_in((&curve, range), (&line, [0.0, 3.0]), tol, m) {
                told += 1;
                let corner = |m: &Meet2| match m {
                    Meet2::Point { at, .. } => at.length() <= 1e-6,
                    Meet2::Overlap { .. } => false,
                };
                assert!(meets.iter().all(corner), "seed {seed}: {meets:?}");
            }
            // Its far end put on the segment, or not excused at its corner.
            let mut back = points;
            back[5] = near + (far - near) * 0.5;
            let knots = KnotVector::clamped(2, &[0.0, 0.3, 0.6, 1.0], &[3, 2, 1, 3]);
            let n = NurbsCurve2::new(knots.unwrap(), back, None).unwrap();
            let back = Curve2::Nurbs2(n.into());
            assert!(!past_a_line((&back, range), excused, [near, far], clear));
            assert!(!past_a_line(
                (&curve, range),
                [false; 2],
                [near, far],
                clear
            ));
        }
        assert!(
            found > 60 && told > 60,
            "{found} taken, {told} by the search"
        );
    }

    /// A post on a polygon, its corners in turn, and its floor's edges, the
    /// one from corner `i` at `i`.
    fn post_on(q: &[[f64; 2]]) -> (Body, FaceId, Vec<EdgeId>) {
        let n = q.len();
        let at = |z: f64| q.iter().map(move |&[x, y]| Point3::new(x, y, z));
        let pts: Vec<Point3> = at(0.0).chain(at(1.0)).collect();
        let mut faces = vec![(0..n).rev().collect::<Vec<_>>(), (n..2 * n).collect()];
        faces.extend((0..n).map(|i| vec![i, (i + 1) % n, n + (i + 1) % n, n + i]));
        let faces: Vec<&[usize]> = faces.iter().map(Vec::as_slice).collect();
        let body = crate::topo::fixture::polyhedron(&pts, &faces);
        let on = |e: &EdgeId, i: usize| {
            let e = &body.edges[*e];
            let ends = [e.start, e.end].map(|v| body.vertices[v].point);
            let (p, q) = (pts[i], pts[(i + 1) % n]);
            ends == [p, q] || ends == [q, p]
        };
        let edges = (0..n)
            .map(|i| body.edges().find(|e| on(e, i)).unwrap())
            .collect();
        let floor = body
            .faces()
            .find(|&f| {
                body.face_loops(f)
                    .flat_map(|l| body.loop_fins(l))
                    .all(|fin| body.vertices[body.edges[body.fins[fin].edge].start].point.z == 0.0)
            })
            .unwrap();
        (body, floor, edges)
    }

    /// #2803: two edges that one operand's face had as they are may come
    /// within tolerance of each other, but not cross. Everything the cut
    /// touched is held to more: an edge it changed against the one it came
    /// near before, and a crossing it made right beside two that are let be.
    #[test]
    fn edges_a_face_had_are_held_only_to_crossing() {
        // Two corners on side 0: of sides 2 and 3, and of sides 4 and 5.
        let corners = |one: f64, two: f64| {
            post_on(&[
                [0.0, 0.0],
                [4.0, 0.0],
                [4.0, 2.0],
                [3.0, -one],
                [2.0, 1.0],
                [1.0, -two],
                [0.0, 2.0],
            ])
        };
        type Made = (Body, FaceId, Vec<EdgeId>);
        // What `of` says each side had, by its place round the floor.
        let crosses = |(body, f, e): &Made, of: &(dyn Fn(usize) -> Vec<(usize, FaceId)> + Sync)| {
            let had = |x: EdgeId| of(e.iter().position(|&y| y == x).unwrap());
            // unmetered: a test.
            outline_crosses(body, *f, false, &had, &Meter::free()).is_some()
        };
        let (one, other) = (
            (0, FaceId::from_index(0)),
            [(1, FaceId::from_index(0)), (0, FaceId::from_index(1))],
        );
        let near = corners(5e-9, 5e-9);
        assert!(crosses(&near, &|_| vec![]), "all new");
        assert!(!crosses(&near, &|_| vec![one]), "all as they were");
        for touched in 0..7 {
            // Sides 1 and 6 come near no side but at their own corners.
            let held = ![1, 6].contains(&touched);
            let had = |i| if i == touched { vec![] } else { vec![one] };
            assert_eq!(crosses(&near, &had), held, "side {touched} changed");
            // Of another operand, or another face of the same one.
            for from in other {
                let had = |i| vec![if i == touched { from } else { one }];
                assert_eq!(crosses(&near, &had), held, "side {touched} from {from:?}");
            }
        }
        // A corner through the side stays a fault, as they were or not.
        for crossed in [corners(5e-9, 1e-6), corners(1e-6, 5e-9)] {
            assert!(crosses(&crossed, &|_| vec![one]), "as they were");
        }
        // The cut's own crossing, right beside a pair that is let be.
        let made = corners(5e-9, 1e-6);
        let had = |i| if i == 4 || i == 5 { vec![] } else { vec![one] };
        assert!(crosses(&made, &had), "the cut's own");
    }
}
