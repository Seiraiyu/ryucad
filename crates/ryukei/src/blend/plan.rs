//! The geometry of each chain of a blend, made before anything is built.
//!
//! A chain is cut at its smooth joins into segments, one blend face each:
//! the edges of a segment share both faces, so one spine and one surface
//! serve them all. Each segment has a rail on the chain's rail face and
//! one on its other face, running along the chain, and the stretch of
//! each it covers: from an end's crossings, from a smooth join's joint,
//! or a whole period round a closed chain. At a plain join the other
//! face's rail is cut where the ball passes the vertex. At a smooth join
//! the two segments' spines meet where the ball touches the smooth edge,
//! and the section of the ball there separates their faces. At a corner,
//! a trim or a mitre the rails end where the geometry made for it says,
//! which needs every chain's carriers first: so the plan is made in two
//! passes, the carriers and rails ([`partials`]) and then the ends
//! ([`finish`]).
//!
//! Round an arc of the ball's own radius the spine shrinks to a point:
//! the ball stands still and turns, and the segment is a patch of the
//! ball itself ([`Ball`], #1826), its rail on the flat face a point.

use super::Near;
use super::chain::{Chain, Class, Run, run_on};
use super::end::{Crossing, EndCurve, EndFail, capped_crossing, crossing, end_curve, on_edge};
use super::fillet::{SurfaceFail, fillet_surface};
use super::rail::{Rail, rail};
use super::spec::Spec;
use super::spine::{Spine, ball_on, nearest, spine};
use super::{BlendKind, chamfer};
use crate::geom::{
    Circle, Curve, Curve2, Frame, Line, Line2, NurbsCurve, Point2, Point3, Surface, Vector2,
    Vector3,
};
use crate::intersect::Failure;
use crate::name::Name;
use crate::tol::{ANGULAR_RESOLUTION, LINEAR_RESOLUTION};
use crate::topo::{Body, EdgeId, FaceId, Sense, VertexId};
use crate::{BlendError, Error};

/// One blend face of a chain.
#[derive(Clone, Debug)]
pub(crate) struct Segment {
    /// Positions in the chain's edges, in order: edges joined at plain
    /// joins.
    pub(crate) edges: Vec<usize>,
    pub(crate) surface: Surface,
    pub(crate) sense: Sense,
    /// The faces the segment lies between: the chain's rail face and its
    /// other face.
    pub(crate) faces: [FaceId; 2],
    /// The rails on those faces, both running along the chain.
    pub(crate) rails: [Rail; 2],
    /// The stretch of each rail's own parameter the segment covers.
    pub(crate) intervals: [[f64; 2]; 2],
    /// The other face's rail parameter at each plain join inside the
    /// segment, in order.
    pub(crate) joins: Vec<f64>,
    /// How far the blend reaches from its edges: the ball's diameter, or
    /// twice a chamfer's larger setback.
    pub(crate) reach: f64,
    /// The rails' parameters are the parameter along a pipe's spine (a
    /// fillet's), so a rail's pcurve on a pipe needs no projection.
    pub(crate) spine: bool,
    /// The segment is a patch of a ball standing still ([`Ball`]): its
    /// rail on the rail face is a point, where the sections at both its
    /// ends start.
    pub(crate) ball: bool,
}

/// The arc of the ball where two segments meet at a smooth join, from the
/// corner on the rail face to the point on the smooth edge.
#[derive(Clone, Debug)]
pub(crate) struct Section {
    pub(crate) curve: Curve,
    pub(crate) interval: [f64; 2],
}

/// What a chain's vertex becomes.
#[derive(Clone, Debug)]
pub(crate) enum Joint {
    Closed,
    /// `crossings` and the end curve's direction are in the order rail
    /// face, other face.
    End {
        face: FaceId,
        crossings: [Crossing; 2],
        curve: Box<EndCurve>,
    },
    /// An open end at a sheet's boundary: as an end, cut off by the plane
    /// of the laminar edges there, `crossings` on them, with no end face;
    /// the end curve is a laminar edge.
    Open {
        crossings: [Crossing; 2],
        curve: Box<EndCurve>,
    },
    Join,
    /// The vertex moves to `point`, the smooth edge's parameter `at`; the
    /// section starts where the rails on the rail face meet.
    SmoothJoin {
        smooth: EdgeId,
        point: Point3,
        at: f64,
        section: Section,
    },
    /// A ball corner, `corner` in the list of corners; the section runs
    /// from where the ball touches the rail face to where it touches the
    /// other face.
    Corner {
        corner: usize,
        section: Section,
    },
    /// Where the chain's blend is trimmed by another's, `trim` in the list
    /// of trims.
    Trim {
        trim: usize,
    },
    /// Where the chain's chamfer is mitred with two others, `mitre` in the
    /// list of mitres.
    Mitre {
        mitre: usize,
    },
    /// An end at a vertex of more edges: `faces` cut the blend off one
    /// after another from the rail face round to the other face, along
    /// `edges` (the rail face's cut, the edges between the end faces, the
    /// other face's cut). The rails cross the cuts at `crossings`, the
    /// blend crosses each edge between in `inner` (the edge's parameter,
    /// the point), and `curves` are the end curves on `faces`, in order.
    Fan {
        faces: Vec<FaceId>,
        edges: Vec<EdgeId>,
        crossings: [Crossing; 2],
        inner: Vec<(f64, Point3)>,
        curves: Vec<EndCurve>,
        /// Where the rail face's cut ran on past its far end into the
        /// first of `faces` (#1786 item 2): `edges[0]` is then the edge it
        /// ran on into, and `edges[1]` the smooth edge between the faces,
        /// at the run's vertex, not this one.
        run: Option<Run>,
    },
}

/// A chain's geometry.
#[derive(Clone, Debug)]
pub(crate) struct Plan {
    pub(crate) segments: Vec<Segment>,
    /// One per chain vertex.
    pub(crate) joints: Vec<Joint>,
}

/// The chain vertices where segments start (positions of their first
/// edges), and whether the chain is one closed segment.
fn boundaries(chain: &Chain) -> (Vec<usize>, bool) {
    let smooth: Vec<usize> = (0..chain.vertices.len())
        .filter(|&i| matches!(chain.classes[i], Class::SmoothJoin { .. }))
        .collect();
    if chain.closed {
        if smooth.is_empty() {
            (vec![0], true)
        } else {
            (smooth, false)
        }
    } else {
        let mut b = vec![0];
        b.extend(smooth);
        (b, false)
    }
}

/// A segment's carrier and rails, before its ends are known.
pub(crate) struct Partial {
    pub(crate) edges: Vec<usize>,
    /// The curve the segment's sections follow, running along the chain:
    /// a fillet's spine, a chamfer's edge.
    pub(crate) carrier: Curve,
    /// A fillet's spine.
    pub(crate) spine: Option<Spine>,
    /// The ball of a fillet whose spine shrinks to a point.
    pub(crate) ball: Option<Ball>,
    /// The rail face and the other face.
    pub(crate) faces: [FaceId; 2],
    /// A fillet's spine's indices of those faces.
    pub(crate) sides: [usize; 2],
    pub(crate) rails: [Rail; 2],
    /// A chamfer's rails fitted on shared knots, where its surface is
    /// ruled.
    pub(crate) ruled: Option<[NurbsCurve; 2]>,
    /// The carrier's parameters the rails cover.
    pub(crate) span: [f64; 2],
    /// The carrier's parameters where each rail starts and ends.
    pub(crate) start: [Option<f64>; 2],
    pub(crate) end: [Option<f64>; 2],
    pub(crate) closed: bool,
    pub(crate) reach: f64,
}

/// The ball of a fillet along an arc of its own radius (within
/// `LINEAR_RESOLUTION`), between a plane and the cylinder curving round
/// the ball: it stands still, touches the plane at one point, and rolls
/// on the cylinder along the arc its [`Partial`] is carried by.
pub(crate) struct Ball {
    centre: Point3,
    radius: f64,
    /// The sphere's sense as a blend face.
    sense: Sense,
}

/// What an end is found to be before the end curve is made.
struct EndAt {
    vertex: usize,
    /// The end face, or none at an open end.
    face: Option<FaceId>,
    /// The surface cutting the blend off: the end face's, or an open
    /// end's plane.
    end: Surface,
    crossings: [Crossing; 2],
}

/// The joint found at a smooth join.
pub(crate) struct SmoothAt {
    pub(crate) vertex: usize,
    pub(crate) smooth: EdgeId,
    pub(crate) point: Point3,
    pub(crate) at: f64,
    pub(crate) section: Section,
}

/// The carriers and rails of a chain's segments, before their ends are
/// known: a fillet's spine, or a chamfer's carrier, per segment.
pub(crate) fn partials(
    body: &Body,
    specs: &[Spec],
    chain: &Chain,
    meter: &crate::work::Meter,
) -> Result<Vec<Partial>, Error> {
    let kind = specs[chain.edges[0].0].kind;
    let (starts, closed) = boundaries(chain);
    let n = chain.edges.len();
    let mut parts: Vec<Partial> = Vec::new();
    for (i, &s) in starts.iter().enumerate() {
        let stop = if closed {
            s + n
        } else if chain.closed {
            let next = starts[(i + 1) % starts.len()];
            if next > s { next } else { next + n }
        } else {
            starts.get(i + 1).copied().unwrap_or(n)
        };
        let edges: Vec<usize> = (s..stop).map(|p| p % n).collect();
        parts.push(match kind {
            BlendKind::Fillet { radius } => {
                fillet_partial(body, specs, chain, edges, radius, closed, meter)?
            }
            BlendKind::Chamfer(c) => {
                chamfer::partial(body, specs, chain, edges, &c, closed, meter)?
            }
        });
    }
    // A ball standing still is built between two segments that travel, on
    // one rail face: their sections meet at the point where it touches.
    let switches = chain.switches();
    for (i, p) in parts.iter().enumerate().filter(|(_, p)| p.ball.is_some()) {
        let k = parts.len();
        let ends = !chain.closed && (i == 0 || i + 1 == k);
        let beside = [(i + k - 1) % k, (i + 1) % k];
        let to = (p.edges[p.edges.len() - 1] + 1) % chain.vertices.len();
        if ends
            || beside[0] == beside[1]
            || beside.iter().any(|&j| parts[j].ball.is_some())
            || [p.edges[0], to].iter().any(|v| switches.contains(v))
        {
            let edge = specs[chain.edges[p.edges[0]].0].name;
            return Err(BlendError::RadiusTooLarge { edge }.into());
        }
    }
    Ok(parts)
}

/// The plan of chain `ci`, its edges all fillets of one radius or all
/// chamfers alike, from its partial segments, once the corners and trims
/// round it are known.
pub(crate) fn finish(
    body: &Body,
    specs: &[Spec],
    chain: &Chain,
    ci: usize,
    mut parts: Vec<Partial>,
    near: &Near,
    meter: &crate::work::Meter,
) -> Result<Plan, Error> {
    let (corners, trims, mitres) = (near.corners, near.trims, near.mitres);
    let kind = specs[chain.edges[0].0].kind;
    let n = chain.edges.len();
    let mut ends: Vec<EndAt> = Vec::new();
    let mut smooths: Vec<SmoothAt> = Vec::new();
    let mut at_corners: Vec<(usize, usize, f64)> = Vec::new();
    let mut at_trims: Vec<(usize, usize)> = Vec::new();
    let mut at_mitres: Vec<(usize, usize)> = Vec::new();
    type FanAt = (usize, Vec<FaceId>, Vec<EdgeId>, [Crossing; 2], Option<Run>);
    let mut fans: Vec<FanAt> = Vec::new();
    for (vi, class) in chain.classes.iter().enumerate() {
        match *class {
            Class::End { face, cuts } => {
                let first = vi == 0;
                let p = if first { 0 } else { parts.len() - 1 };
                let spec = &specs[chain.edges[if first { 0 } else { n - 1 }].0];
                let part = &mut parts[p];
                let surface = &body.surfaces[body.faces[face].surface];
                let v = chain.vertices[vi];
                let mut x = Vec::with_capacity(2);
                let mut sides_cuts = [cuts[0]; 2];
                let mut runs: [Option<Run>; 2] = [None, None];
                for side in 0..2 {
                    let f = part.faces[side];
                    let cut = cuts[usize::from(spec.faces[1] == f)];
                    sides_cuts[side] = cut;
                    let rl = &part.rails[side];
                    let range = [rl.param(part.span[0]), rl.param(part.span[1])];
                    let near = body.vertices[v].point;
                    let c = crossing(body, rl, range, surface, cut, near, meter)
                        .or_else(|e| match e {
                            EndFail::Overflow => {
                                // The cut running on tangentially past its
                                // far end, smoothly into another end face
                                // (#1786 item 2), and only then a concave
                                // blend's rail past its end face's
                                // footprint, the end face carried on
                                // (#1758).
                                // Side 0 only: `finish` takes a run there
                                // alone (32.C), so side 1 goes straight to
                                // the capped crossing, as before 32.C
                                // (#1858); a chain whose run lies on side 1
                                // is flipped where that fails.
                                let on = if side == 0 {
                                    run_on(body, cut, v, f, face, spec.kind.reach()).and_then(|r| {
                                        let next = &body.surfaces[body.faces[r.face].surface];
                                        crossing(body, rl, range, next, r.next, near, meter)
                                            .ok()
                                            .map(|c| (r, c))
                                    })
                                } else {
                                    None
                                };
                                match on {
                                    Some((r, c)) => {
                                        runs[side] = Some(r);
                                        Ok(c)
                                    }
                                    None => {
                                        capped_crossing(body, rl, range, surface, cut, near, meter)
                                    }
                                }
                            }
                            e => Err(e),
                        })
                        .map_err(|e| {
                            end_error(e, spec.name, body.faces[f].name, body.faces[face].name)
                        })?;
                    let t = (c.tau - rl.map[0]) / rl.map[1];
                    if first {
                        part.start[side] = Some(t);
                    } else {
                        part.end[side] = Some(t);
                    }
                    x.push(c);
                }
                match runs {
                    [None, None] => ends.push(EndAt {
                        vertex: vi,
                        face: Some(face),
                        end: surface.clone(),
                        crossings: [x[0], x[1]],
                    }),
                    // The rail face's cut runs on: a fan of the end face
                    // and the face past it, round a vertex the build makes
                    // by taking the run's away.
                    [Some(r), None] => fans.push((
                        vi,
                        vec![r.face, face],
                        vec![r.next, r.smooth, sides_cuts[1]],
                        [x[0], x[1]],
                        Some(r),
                    )),
                    _ => {
                        return Err(end_error(
                            EndFail::Overflow,
                            spec.name,
                            body.faces[part.faces[1]].name,
                            body.faces[face].name,
                        ));
                    }
                }
            }
            Class::Open { cuts } => {
                let first = vi == 0;
                let p = if first { 0 } else { parts.len() - 1 };
                let spec = &specs[chain.edges[if first { 0 } else { n - 1 }].0];
                let v = chain.vertices[vi];
                let at = body.vertices[v].name;
                let plane = open_plane(body, v, cuts).ok_or(BlendError::Unsupported { at })?;
                let part = &mut parts[p];
                let mut x = Vec::with_capacity(2);
                for side in 0..2 {
                    let f = part.faces[side];
                    let cut = cuts[usize::from(spec.faces[1] == f)];
                    let rl = &part.rails[side];
                    let range = [rl.param(part.span[0]), rl.param(part.span[1])];
                    let near = body.vertices[v].point;
                    let c = crossing(body, rl, range, &plane, cut, near, meter)
                        .map_err(|e| end_error(e, spec.name, body.faces[f].name, at))?;
                    let t = (c.tau - rl.map[0]) / rl.map[1];
                    if first {
                        part.start[side] = Some(t);
                    } else {
                        part.end[side] = Some(t);
                    }
                    x.push(c);
                }
                ends.push(EndAt {
                    vertex: vi,
                    face: None,
                    end: plane,
                    crossings: [x[0], x[1]],
                });
            }
            Class::SmoothJoin { smooth, .. } => {
                let after = parts
                    .iter()
                    .position(|p| p.edges[0] == vi)
                    .expect("a segment starts at a smooth join");
                let before = (after + parts.len() - 1) % parts.len();
                let (a, b) = (&parts[before], &parts[after]);
                let j = match kind {
                    // Found from the side that travels.
                    BlendKind::Fillet { .. } if a.ball.is_some() => {
                        let j = fillet_joint(body, chain, b, a, vi, smooth)?;
                        Joint2 {
                            ta: j.tb,
                            tb: j.ta,
                            at: j.at,
                        }
                    }
                    BlendKind::Fillet { .. } => fillet_joint(body, chain, a, b, vi, smooth)?,
                    BlendKind::Chamfer(_) => chamfer::joint(body, chain, a, b, vi, smooth)?,
                };
                parts[before].end = [Some(j.ta); 2];
                parts[after].start = [Some(j.tb); 2];
                smooths.push(j.at);
            }
            Class::Corner => {
                let first = vi == 0;
                let p = if first { 0 } else { parts.len() - 1 };
                let ci = corners
                    .iter()
                    .position(|c| c.vertex == chain.vertices[vi])
                    .expect("a corner at a corner vertex");
                let part = &mut parts[p];
                let at = body.vertices[chain.vertices[vi]].name;
                let spine = part.spine.as_ref().ok_or(BlendError::Unsupported { at })?;
                let (t, d) = nearest(&spine.curve, part.span, corners[ci].centre);
                if d > 10.0 * spine.tolerance.max(LINEAR_RESOLUTION) {
                    return Err(BlendError::Uncertain { at }.into());
                }
                if first {
                    part.start = [Some(t); 2];
                } else {
                    part.end = [Some(t); 2];
                }
                at_corners.push((vi, ci, t));
            }
            Class::Trim => {
                let first = vi == 0;
                let p = if first { 0 } else { parts.len() - 1 };
                let (ti, end) = trims
                    .iter()
                    .enumerate()
                    .find_map(|(ti, t)| {
                        t.ends
                            .iter()
                            .find(|e| e.chain == ci && e.first == first)
                            .filter(|_| t.vertex == chain.vertices[vi])
                            .map(|e| (ti, e))
                    })
                    .expect("a trim at a trim vertex");
                let part = &mut parts[p];
                for side in 0..2 {
                    let t = end.ends[usize::from(part.faces[side] != trims[ti].shared)];
                    if first {
                        part.start[side] = Some(t);
                    } else {
                        part.end[side] = Some(t);
                    }
                }
                at_trims.push((vi, ti));
            }
            Class::Mitre => {
                let first = vi == 0;
                let p = if first { 0 } else { parts.len() - 1 };
                let (mi, end) = mitres
                    .iter()
                    .enumerate()
                    .filter(|(_, m)| m.vertex == chain.vertices[vi])
                    .find_map(|(mi, m)| {
                        m.ends
                            .iter()
                            .find(|e| e.chain == ci && e.first == first)
                            .map(|e| (mi, e))
                    })
                    .expect("a mitre at a mitre vertex");
                let part = &mut parts[p];
                for side in 0..2 {
                    let t = end.param(part.faces[side]);
                    if first {
                        part.start[side] = Some(t);
                    } else {
                        part.end[side] = Some(t);
                    }
                }
                at_mitres.push((vi, mi));
            }
            Class::Fan => {
                let first = vi == 0;
                let p = if first { 0 } else { parts.len() - 1 };
                let spec = &specs[chain.edges[if first { 0 } else { n - 1 }].0];
                let v = chain.vertices[vi];
                let at = body.vertices[v].name;
                let part = &mut parts[p];
                let (faces, edges) = super::chain::fan_from(body, spec.edge, v, part.faces[0])
                    .ok_or(BlendError::Unsupported { at })?;
                let near = body.vertices[v].point;
                let mut x = Vec::with_capacity(2);
                for side in 0..2 {
                    let (face, cut) = if side == 0 {
                        (faces[0], edges[0])
                    } else {
                        (faces[faces.len() - 1], edges[edges.len() - 1])
                    };
                    let surface = &body.surfaces[body.faces[face].surface];
                    let rl = &part.rails[side];
                    let range = [rl.param(part.span[0]), rl.param(part.span[1])];
                    let f = part.faces[side];
                    let c = crossing(body, rl, range, surface, cut, near, meter).map_err(|e| {
                        end_error(e, spec.name, body.faces[f].name, body.faces[face].name)
                    })?;
                    let t = (c.tau - rl.map[0]) / rl.map[1];
                    if first {
                        part.start[side] = Some(t);
                    } else {
                        part.end[side] = Some(t);
                    }
                    x.push(c);
                }
                fans.push((vi, faces, edges, [x[0], x[1]], None));
            }
            Class::Closed | Class::Join | Class::Rolled { .. } => {}
        }
    }
    let mut segments = Vec::with_capacity(parts.len());
    for part in &parts {
        segments.push(segment(body, specs, chain, part)?);
    }
    let mut joints: Vec<Joint> = chain
        .classes
        .iter()
        .map(|c| match c {
            Class::Closed => Joint::Closed,
            _ => Joint::Join,
        })
        .collect();
    for e in ends {
        let (seg, part) = if e.vertex == 0 {
            (&segments[0], &parts[0])
        } else {
            (&segments[segments.len() - 1], &parts[parts.len() - 1])
        };
        let vertex = chain.vertices[e.vertex];
        let curve = end_curve(
            &seg.surface,
            &e.end,
            e.crossings[0].point,
            e.crossings[1].point,
            body.vertices[vertex].point,
            seg.reach,
            &|m| on_face(part, m),
            meter,
        )
        .map_err(|f| match f {
            EndFail::Unsupported => BlendError::Unsupported {
                at: e
                    .face
                    .map_or(body.vertices[vertex].name, |f| body.faces[f].name),
            },
            _ => BlendError::Uncertain {
                at: body.vertices[vertex].name,
            },
        })?;
        joints[e.vertex] = match e.face {
            Some(face) => Joint::End {
                face,
                crossings: e.crossings,
                curve: Box::new(curve),
            },
            None => Joint::Open {
                crossings: e.crossings,
                curve: Box::new(curve),
            },
        };
    }
    for (vi, ci, t) in at_corners {
        let part = if vi == 0 {
            &parts[0]
        } else {
            &parts[parts.len() - 1]
        };
        let corner = &corners[ci];
        let at = body.vertices[corner.vertex].name;
        let spine = part.spine.as_ref().ok_or(BlendError::Unsupported { at })?;
        let section = ball_section(
            spine.curve.point(t),
            corner.radius,
            corner.foot(part.faces[0]),
            corner.foot(part.faces[1]),
        )
        .ok_or(BlendError::Uncertain { at })?;
        joints[vi] = Joint::Corner {
            corner: ci,
            section,
        };
    }
    for (vi, faces, edges, crossings, run) in fans {
        let (seg, part) = if vi == 0 {
            (&segments[0], &parts[0])
        } else {
            (&segments[segments.len() - 1], &parts[parts.len() - 1])
        };
        let v = chain.vertices[vi];
        let near = body.vertices[v].point;
        let at = body.vertices[v].name;
        let uncertain = || -> Error { BlendError::Uncertain { at }.into() };
        // Where the blend crosses each edge between the end faces.
        let mut points = vec![crossings[0].point];
        let mut inner = Vec::new();
        for &g in &edges[1..edges.len() - 1] {
            let e = &body.edges[g];
            let curve = &body.curves[e.curve];
            let tol = e.tolerance.get().max(LINEAR_RESOLUTION);
            let hits = match &seg.surface {
                Surface::Pipe(_) => {
                    crate::intersect::curve_pipe_in(curve, e.interval, &seg.surface, tol, meter)
                }
                s => crate::intersect::curve_surface_in(curve, e.interval, s, tol, meter),
            }
            .map_err(|_| uncertain())?;
            let mut best: Option<(f64, f64, Point3)> = None;
            for h in hits {
                let crate::intersect::CurveHit::Point { t, point, .. } = h else {
                    return Err(uncertain());
                };
                let d = point.distance(near);
                if e.interval[0] < t && t < e.interval[1] && best.is_none_or(|b| d < b.0) {
                    best = Some((d, t, point));
                }
            }
            let (_, t, point) = best.ok_or(BlendError::Overflow {
                edge: specs[chain.edges[seg.edges[0]].0].name,
                face: body.faces[faces[0]].name,
            })?;
            inner.push((t, point));
            points.push(point);
        }
        points.push(crossings[1].point);
        let mut curves = Vec::with_capacity(faces.len());
        for (k, &f) in faces.iter().enumerate() {
            let end = &body.surfaces[body.faces[f].surface];
            let c = end_curve(
                &seg.surface,
                end,
                points[k],
                points[k + 1],
                near,
                seg.reach,
                &|m| on_face(part, m),
                meter,
            )
            .map_err(|e| match e {
                EndFail::Unsupported => BlendError::Unsupported {
                    at: body.faces[f].name,
                },
                _ => BlendError::Uncertain { at },
            })?;
            curves.push(c);
        }
        joints[vi] = Joint::Fan {
            faces,
            edges,
            crossings,
            inner,
            curves,
            run,
        };
    }
    for (vi, ti) in at_trims {
        joints[vi] = Joint::Trim { trim: ti };
    }
    for (vi, mi) in at_mitres {
        joints[vi] = Joint::Mitre { mitre: mi };
    }
    for s in smooths {
        joints[s.vertex] = Joint::SmoothJoin {
            smooth: s.smooth,
            point: s.point,
            at: s.at,
            section: s.section,
        };
    }
    Ok(Plan { segments, joints })
}

/// The spine and rails of the segment of `edges` (chain positions), for
/// fillets of `radius`.
fn fillet_partial(
    body: &Body,
    specs: &[Spec],
    chain: &Chain,
    edges: Vec<usize>,
    radius: f64,
    closed: bool,
    meter: &crate::work::Meter,
) -> Result<Partial, Error> {
    let (k, forward) = chain.edges[edges[0]];
    let spec = &specs[k];
    if !closed && edges.len() == 1 {
        if let Some(p) = still_ball(body, specs, chain, edges[0], radius) {
            return Ok(p);
        }
    }
    let mut s = spine(body, spec, radius, meter)?;
    if !forward {
        s = s.reversed();
    }
    for &p in &edges[1..] {
        let other = &specs[chain.edges[p].0];
        if !ball_on(body, other, &s) {
            return Err(BlendError::Uncertain { at: other.name }.into());
        }
    }
    let rail_side = chain.rail_side_at(specs, edges[0]);
    let sides = [rail_side, 1 - rail_side];
    let faces = sides.map(|i| spec.faces[i]);
    let surfaces = sides.map(|i| s.supports[i].clone());
    let span = match s.curve.period() {
        Some(p) if !closed => [s.mid - p / 2.0, s.mid + p / 2.0],
        _ => s.range,
    };
    let mut rails = Vec::with_capacity(2);
    for side in 0..2 {
        let fail = |f| -> Error {
            let at = spec.name;
            match f {
                Failure::Unsupported => BlendError::Unsupported { at },
                Failure::Uncertain => BlendError::Uncertain { at },
            }
            .into()
        };
        let mut r = rail(&s, &surfaces[side], sides[side], span, meter).map_err(fail)?;
        let own = &body.surfaces[body.faces[faces[side]].surface];
        if own != &surfaces[side] && super::spine::twin(own).is_some() {
            r = super::rail::onto(r, own, span, meter).map_err(fail)?;
        }
        rails.push(r);
    }
    let (start, end) = if closed {
        ([Some(span[0]); 2], [Some(span[1]); 2])
    } else {
        ([None; 2], [None; 2])
    };
    Ok(Partial {
        edges,
        carrier: s.curve.clone(),
        spine: Some(s),
        ball: None,
        faces,
        sides,
        rails: [rails[0].clone(), rails[1].clone()],
        ruled: None,
        span,
        start,
        end,
        closed,
        reach: 2.0 * radius,
    })
}

/// The segment of the chain's edge `at` where the ball stands still
/// ([`Ball`]): an arc of the ball's radius, within `LINEAR_RESOLUTION`,
/// between a plane (the rail face) and a cylinder that curves round the
/// ball, both square to the arc's axis. `None` for any other edge, whose
/// ball travels or doesn't fit.
fn still_ball(
    body: &Body,
    specs: &[Spec],
    chain: &Chain,
    at: usize,
    radius: f64,
) -> Option<Partial> {
    let (k, forward) = chain.edges[at];
    let spec = &specs[k];
    let e = &body.edges[spec.edge];
    let Curve::Circle(c) = &body.curves[e.curve] else {
        return None;
    };
    if (c.radius() - radius).abs() > LINEAR_RESOLUTION {
        return None;
    }
    let rail_side = chain.rail_side_at(specs, at);
    let sides = [rail_side, 1 - rail_side];
    let faces = sides.map(|i| spec.faces[i]);
    let [flat, wall] = faces.map(|f| &body.faces[f]);
    let (plane, cylinder) = (&body.surfaces[flat.surface], &body.surfaces[wall.surface]);
    if !matches!((plane, cylinder), (Surface::Plane(_), Surface::Cylinder(_))) {
        return None;
    }
    let z = c.frame().z().get();
    let out = match flat.sense {
        Sense::Forward => plane.frame()?.z().get(),
        Sense::Reversed => -plane.frame()?.z().get(),
    };
    let square = |d: Vector3| d.cross(z).length() <= 10.0 * ANGULAR_RESOLUTION;
    if !square(out) || !square(cylinder.frame()?.z().get()) {
        return None;
    }
    let (inside, sense) = match super::convex::bend(body, spec.edge) {
        Ok(super::convex::Bend::Convex) => (-out, Sense::Forward),
        Ok(super::convex::Bend::Concave) => (out, Sense::Reversed),
        _ => return None,
    };
    // The ball lies within the cylinder: under a convex edge the solid
    // does, over a concave one the space does.
    if wall.sense != sense {
        return None;
    }
    // Where the ball touches the flat face, and its centre.
    let pole = c.frame().origin();
    let centre = pole + inside * radius;
    // The rail on the cylinder: the edge's arc, moved to the centre.
    let frame = Frame::new(centre, z, c.frame().x().get()).ok()?;
    let mut arc = Curve::Circle(Circle::new(frame, c.radius()).ok()?);
    let mut span = e.interval;
    if !forward {
        let (back, sum) = arc.reversed();
        arc = back;
        span = [sum - span[1], sum - span[0]];
    }
    // Past both ends, so a join that rounds just outside the arc is found
    // there ([`nearest`]) and not at its far end.
    let pad = (span[1] - span[0]) / 8.0;
    let span = [span[0] - pad, span[1] + pad];
    let pcurve = crate::pcurve::exact(cylinder, &arc, span, 10.0 * LINEAR_RESOLUTION)?;
    let uv = plane.project(pole).param;
    let uv = Point2::new(uv.0, uv.1);
    // The rail on the flat face: the point, at every parameter.
    let still = [0.0, 0.0];
    let point = Rail {
        curve: Curve::Line(Line::through(pole, pole + c.frame().x().get()).ok()?),
        map: still,
        pcurve: (
            Curve2::Line2(Line2::new(uv, Vector2::new(1.0, 0.0)).ok()?),
            still,
        ),
        tolerance: LINEAR_RESOLUTION,
        on_blend: None,
    };
    let rail = Rail {
        curve: arc.clone(),
        map: [0.0, 1.0],
        pcurve,
        tolerance: LINEAR_RESOLUTION,
        on_blend: None,
    };
    Some(Partial {
        edges: vec![at],
        carrier: arc,
        spine: None,
        ball: Some(Ball {
            centre,
            radius,
            sense,
        }),
        faces,
        sides,
        rails: [point, rail],
        ruled: None,
        span,
        start: [None; 2],
        end: [None; 2],
        closed: false,
        reach: 2.0 * radius,
    })
}

/// A finished segment: its surface over the stretch its rails cover, and
/// the other face's rail parameters at its plain joins.
fn segment(body: &Body, specs: &[Spec], chain: &Chain, part: &Partial) -> Result<Segment, Error> {
    let name = specs[chain.edges[part.edges[0]].0].name;
    let uncertain = || -> Error { BlendError::Uncertain { at: name }.into() };
    let mut ts = [[0.0; 2]; 2];
    for (side, t) in ts.iter_mut().enumerate() {
        let (Some(a), Some(b)) = (part.start[side], part.end[side]) else {
            return Err(uncertain());
        };
        if b <= a {
            return Err(BlendError::Overflow {
                edge: name,
                face: body.faces[part.faces[side]].name,
            }
            .into());
        }
        *t = [a, b];
    }
    let lo = ts[0][0].min(ts[1][0]);
    let hi = ts[0][1].max(ts[1][1]);
    let range = if part.closed {
        part.span
    } else {
        let margin = (hi - lo) / 4.0;
        [lo - margin, hi + margin]
    };
    let (surface, sense) = match (&part.spine, &part.ball) {
        (Some(spine), _) => fillet_face(body, part, spine, range, name)?,
        (None, Some(ball)) => {
            let [point, rail] = &part.rails;
            let feet = [
                point.curve.point(point.param(lo)),
                rail.curve.point(rail.param(lo)),
                rail.curve.point(rail.param(hi)),
            ];
            let s = super::corner::sphere(ball.centre, ball.radius, &feet);
            (s.ok_or_else(uncertain)?, ball.sense)
        }
        (None, None) => chamfer::face(body, specs, chain, part, name)?,
    };
    let mut joins = Vec::new();
    for &p in &part.edges[1..] {
        let v = body.vertices[chain.vertices[p]].point;
        let (t, _) = nearest(&part.carrier, ts[1], v);
        // The ball passes a plain join's vertex within the other rail,
        // or the edge before it has no piece of that rail left (#1711).
        if !within_rail(&part.rails[1], ts[1], t) {
            return Err(BlendError::Overflow {
                edge: name,
                face: body.faces[part.faces[1]].name,
            }
            .into());
        }
        joins.push(part.rails[1].param(t));
    }
    let intervals = [0, 1].map(|side| ts[side].map(|t| part.rails[side].param(t)));
    Ok(Segment {
        edges: part.edges.clone(),
        surface,
        sense,
        faces: part.faces,
        rails: part.rails.clone(),
        intervals,
        joins,
        reach: part.reach,
        spine: part.spine.is_some(),
        ball: part.ball.is_some(),
    })
}

/// Whether the spine's `t`, in `range` (as [`nearest`] clamps it), leaves
/// a piece of `rail` on both sides: each end of the rail over `range` more
/// than [`LINEAR_RESOLUTION`] from the rail's point at `t`.
/// A chord is never longer than its arc, so a piece is never taken for
/// longer than it is; one within the resolution is no piece (#1711).
fn within_rail(rail: &Rail, range: [f64; 2], t: f64) -> bool {
    let at = |t: f64| rail.curve.point(rail.param(t));
    let p = at(t);
    range
        .iter()
        .all(|&end| at(end).distance(p) > LINEAR_RESOLUTION)
}

/// A fillet's surface over the spine's parameters `range`.
pub(crate) fn fillet_face(
    body: &Body,
    part: &Partial,
    spine: &Spine,
    range: [f64; 2],
    name: Name,
) -> Result<(Surface, Sense), Error> {
    let surfaces = part
        .faces
        .map(|f| body.surfaces[body.faces[f].surface].clone());
    let feet = [0, 1].map(|i| spine.foot(i, spine.mid));
    // An analytic face anchors a pipe on its foot; failing that, the
    // first face anchors it on its rail.
    let j = usize::from(surfaces[0].frame().is_none() && surfaces[1].frame().is_some());
    let k = spine
        .faces
        .iter()
        .position(|&f| f == part.faces[j])
        .expect("a fillet's face is one of its spine's");
    fillet_surface(spine, (&spine.supports[k], k), range, feet).map_err(|f| {
        match f {
            SurfaceFail::TooLarge => BlendError::RadiusTooLarge { edge: name },
            SurfaceFail::Unsupported => BlendError::Unsupported { at: name },
            // The edge's own sliver, which another radius won't mend; one
            // the spine's fit made, it may.
            SurfaceFail::ShortSpan => match body.by_name(name) {
                Some(crate::topo::EntityId::Edge(e))
                    if super::short_span(body, e, spine.radius).is_some() =>
                {
                    BlendError::Unsupported { at: name }
                }
                _ => BlendError::RadiusTooLarge { edge: name },
            },
        }
        .into()
    })
}

/// Where two segments' carriers meet at a smooth join.
pub(crate) struct Joint2 {
    pub(crate) ta: f64,
    pub(crate) tb: f64,
    pub(crate) at: SmoothAt,
}

/// The joint of fillets at chain vertex `vi`, a smooth join on `smooth`,
/// between the segment `a` ending there and `b` starting there: the ball
/// on `a`'s spine whose foot on `a`'s other face lies on the smooth edge
/// (by the secant method on the foot's signed distance from the edge
/// across the face), on `b`'s spine too. Where `b`'s ball stands still
/// ([`Ball`]), its rail passes that foot. Which of the two comes first
/// along the chain doesn't matter.
fn fillet_joint(
    body: &Body,
    chain: &Chain,
    a: &Partial,
    b: &Partial,
    vi: usize,
    smooth: EdgeId,
) -> Result<Joint2, Error> {
    let vertex: VertexId = chain.vertices[vi];
    let at = body.vertices[vertex].name;
    let uncertain = || -> Error { BlendError::Uncertain { at }.into() };
    let le = &body.edges[smooth];
    let lc = &body.curves[le.curve];
    let surfaces = a
        .faces
        .map(|f| body.surfaces[body.faces[f].surface].clone());
    let sa = a.spine.as_ref().ok_or_else(uncertain)?;
    let foot = |t: f64, side: usize| sa.foot(a.sides[side], t);
    // The side whose face meets the smooth edge: the other face, or at a
    // switch (see [`Chain::switches`]) the rail face.
    let s = smooth_side(chain, a, vi);
    let other = &surfaces[s];
    // The foot's signed distance from the smooth edge, across the face.
    let across = |t: f64| -> Option<f64> {
        let p = foot(t, s);
        let s = lc.project(p).param;
        let e = lc.eval(s);
        let (u, v) = other.project(e.point).param;
        let n = other.normal(u, v)?.get();
        let w = n.cross(e.d1).normalize()?.get();
        Some((p - e.point).dot(w))
    };
    let v = body.vertices[vertex].point;
    let (t0, _) = nearest(&sa.curve, a.span, v);
    let h = (a.span[1] - a.span[0]) * 1e-3;
    let (mut x0, mut x1) = (t0 - h, t0);
    let (mut f0, mut f1) = (
        across(x0).ok_or_else(uncertain)?,
        across(x1).ok_or_else(uncertain)?,
    );
    for _ in 0..60 {
        if f1 == f0 || f1.abs() <= 1e-15 {
            break;
        }
        let x2 = x1 - f1 * (x1 - x0) / (f1 - f0);
        (x0, f0) = (x1, f1);
        x1 = x2;
        f1 = across(x1).ok_or_else(uncertain)?;
    }
    if f1.abs() > LINEAR_RESOLUTION {
        return Err(uncertain());
    }
    let ta = x1;
    let c = sa.curve.point(ta);
    let corner = foot(ta, 1 - s);
    let point = foot(ta, s);
    let (on, tolerance) = match &b.spine {
        Some(sb) => (c, sb.tolerance),
        None => (point, b.rails[1].tolerance),
    };
    let (tb, d) = nearest(&b.carrier, b.span, on);
    if d > 10.0 * sa.tolerance.max(tolerance) {
        return Err(uncertain());
    }
    let reach = le.tolerance.get() + 10.0 * LINEAR_RESOLUTION;
    let Some(param) = on_edge(lc, le.interval, point, reach) else {
        return Err(BlendError::Overflow {
            edge: body.edges[smooth].name,
            face: body.faces[a.faces[s]].name,
        }
        .into());
    };
    // The section: the ball's circle in the plane normal to the spine,
    // from the corner to the point on the smooth edge.
    let section = ball_section(c, sa.radius, corner, point).ok_or_else(uncertain)?;
    Ok(Joint2 {
        ta,
        tb,
        at: SmoothAt {
            vertex: vi,
            smooth,
            point,
            at: param,
            section,
        },
    })
}

/// Which of segment `a`'s sides (0 its rail face, 1 its other face) meets
/// the smooth edge at the smooth join `vi` it ends at: the side whose
/// face the two edges there don't share. That is its other face, except
/// at a switch, where `a` rails on the face that meets the smooth edge.
pub(crate) fn smooth_side(chain: &Chain, a: &Partial, vi: usize) -> usize {
    match chain.classes[vi] {
        Class::SmoothJoin { common, .. } => usize::from(a.faces[0] == common),
        _ => 1,
    }
}

/// Where a point `m` of a segment's surface lies against its face: at
/// least 0 on it, below 0 round the back of the surface. For a fillet,
/// how much nearer the middle of the section through `m` it is than the
/// rails are (in the cosine of the angle about the spine); for a chamfer,
/// how far outside the section's line between the rails it is, against
/// that line's length.
pub(crate) fn on_face(part: &Partial, m: Point3) -> f64 {
    let (t, _) = nearest(&part.carrier, part.span, m);
    let [a, b] = [0, 1].map(|s| part.rails[s].curve.point(part.rails[s].param(t)));
    match &part.spine {
        Some(spine) => {
            let c = spine.curve.point(t);
            let unit = |v: crate::geom::Vector3| v.normalize().map(|u| u.get());
            let (Some(mid), Some(ua), Some(um)) =
                (unit((a - c) + (b - c)), unit(a - c), unit(m - c))
            else {
                return f64::NEG_INFINITY;
            };
            um.dot(mid) - ua.dot(mid)
        }
        None => {
            let ab = b - a;
            let len2 = ab.length_squared();
            let l = ((m - a).dot(ab) / len2).clamp(0.0, 1.0);
            -(a + ab * l).distance(m) / len2.sqrt()
        }
    }
}

/// The arc of the ball about `c` of `radius` from `from` to `to`, in the
/// plane through all three.
pub(crate) fn ball_section(c: Point3, radius: f64, from: Point3, to: Point3) -> Option<Section> {
    let (x, y) = (from - c, to - c);
    let z = x.cross(y);
    let frame = Frame::new(c, z, x).ok()?;
    let circle = Circle::new(frame, radius).ok()?;
    let phi = crate::math::atan2(z.length(), x.dot(y));
    Some(Section {
        curve: Curve::Circle(circle),
        interval: [0.0, phi],
    })
}

/// The plane an open end at `v` lies in: through `v` and both laminar
/// `cuts`, each within its tolerance (and ten resolutions) of it at 17
/// samples. `None` where they leave `v` along one line, or don't lie in
/// one plane: an open end the blend doesn't build.
pub(crate) fn open_plane(body: &Body, v: VertexId, cuts: [EdgeId; 2]) -> Option<Surface> {
    let p = body.vertices[v].point;
    let [t0, t1] = cuts.map(|c| super::convex::leaving(body, c, v).map(|(d, _)| d.get()));
    let (t0, t1) = (t0?, t1?);
    let normal = t0.cross(t1);
    if normal.length() <= 1e-6 {
        return None;
    }
    let frame = Frame::new(p, normal, t0).ok()?;
    let z = frame.z().get();
    for c in cuts {
        let e = &body.edges[c];
        let curve = &body.curves[e.curve];
        let tol = e.tolerance.get() + 10.0 * LINEAR_RESOLUTION;
        let [a, b] = e.interval;
        for i in 0..17 {
            let q = curve.point(a + (b - a) * i as f64 / 16.0);
            if (q - p).dot(z).abs() > tol {
                return None;
            }
        }
    }
    Some(Surface::Plane(crate::geom::Plane::new(frame)))
}

/// The error for a failed end.
pub(crate) fn end_error(e: EndFail, edge: Name, face: Name, end: Name) -> Error {
    match e {
        EndFail::Overflow => BlendError::Overflow { edge, face },
        EndFail::Unsupported => BlendError::Unsupported { at: end },
        EndFail::Uncertain => BlendError::Uncertain { at: edge },
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blend::chain::chains;
    use crate::blend::spec::resolve;
    use crate::blend::tests::{block, edge_of, slot};
    use crate::blend::{BlendKind, EdgeBlend};
    use crate::geom::Rigid;
    use crate::name::{FaceRole, OpKey};

    /// A plain join is within the other rail only where a piece of it,
    /// longer than the resolution, is left on both sides (#1711): never by
    /// a raw comparison of parameters.
    #[test]
    fn a_join_is_within_a_rail_only_past_the_resolution() {
        // A rail along x, at twice the spine's parameter from 1.
        let rail = Rail {
            curve: Curve::Line(
                Line::through(Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)).unwrap(),
            ),
            map: [1.0, 2.0],
            pcurve: (
                Curve2::Line2(
                    Line2::through(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)).unwrap(),
                ),
                [0.0, 1.0],
            ),
            tolerance: LINEAR_RESOLUTION,
            on_blend: None,
        };
        let range = [0.0, 1.0];
        assert!(within_rail(&rail, range, 0.5));
        // Clamped to an end: no piece left.
        assert!(!within_rail(&rail, range, 0.0));
        assert!(!within_rail(&rail, range, 1.0));
        // Inside by parameter, but by under the resolution along the rail
        // (twice the spine's step): a raw test would take it.
        let near = LINEAR_RESOLUTION / 4.0;
        assert!(0.0 < near && near < 1.0);
        assert!(!within_rail(&rail, range, near));
        assert!(!within_rail(&rail, range, 1.0 - near));
        // Past the resolution along the rail.
        let past = LINEAR_RESOLUTION;
        assert!(within_rail(&rail, range, past));
        assert!(within_rail(&rail, range, 1.0 - past));
    }

    fn plan_of(b: &Body, edges: &[Name], r: f64) -> Result<Vec<Plan>, Error> {
        let blends: Vec<EdgeBlend> = edges
            .iter()
            .map(|&edge| EdgeBlend {
                edge,
                kind: BlendKind::Fillet { radius: r },
            })
            .collect();
        let specs = resolve(b, &blends)?;
        chains(b, &specs)?
            .iter()
            .enumerate()
            .map(|(ci, c)| {
                let near = Near {
                    corners: &[],
                    trims: &[],
                    mitres: &[],
                };
                finish(
                    b,
                    &specs,
                    c,
                    ci,
                    // unmetered: a test
                    partials(b, &specs, c, &crate::work::Meter::free())?,
                    &near,
                    // unmetered: a test
                    &crate::work::Meter::free(),
                )
            })
            .collect()
    }

    /// Every rail's ends where the plan says, on the segment's surface.
    fn rails_on_surfaces(p: &Plan) {
        for s in &p.segments {
            for side in 0..2 {
                for t in s.intervals[side] {
                    let q = s.rails[side].curve.point(t);
                    assert!(s.surface.distance(q) < 1e-9, "{}", s.surface.distance(q));
                }
            }
        }
    }

    #[test]
    fn a_box_edge_is_one_segment_between_two_ends() {
        let b = block();
        let p = plan_of(&b, &[edge_of(&b, FaceRole::PlusX, FaceRole::PlusZ)], 0.2).unwrap();
        assert_eq!(p.len(), 1);
        let p = &p[0];
        assert_eq!(p.segments.len(), 1);
        assert!(matches!(p.segments[0].surface, Surface::Cylinder(_)));
        assert!(p.joints.iter().all(|j| matches!(j, Joint::End { .. })));
        for side in 0..2 {
            let [a, z] = p.segments[0].intervals[side];
            // A rail runs the edge's whole length: the end faces are
            // square to it.
            assert!((z - a - 1.0).abs() < 1e-12, "{a} {z}");
        }
        rails_on_surfaces(p);
        for j in &p.joints {
            let Joint::End {
                crossings, curve, ..
            } = j
            else {
                panic!()
            };
            assert!(
                curve
                    .curve
                    .point(curve.interval[0])
                    .distance(crossings[0].point)
                    < 1e-9
            );
            assert!(
                curve
                    .curve
                    .point(curve.interval[1])
                    .distance(crossings[1].point)
                    < 1e-9
            );
        }
    }

    #[test]
    fn a_slots_cap_is_four_segments_meeting_in_sections() {
        let b = slot();
        let mut caps: Vec<Name> = b
            .edges()
            .filter(|&e| {
                let ed = b.edge(e).unwrap();
                b.vertex(ed.start).unwrap().point.z > 0.5 && b.vertex(ed.end).unwrap().point.z > 0.5
            })
            .map(|e| b.edge(e).unwrap().name)
            .collect();
        caps.sort();
        let p = plan_of(&b, &caps, 0.1).unwrap().remove(0);
        assert_eq!(p.segments.len(), 4);
        let (cyl, tor) = p.segments.iter().fold((0, 0), |(c, t), s| match s.surface {
            Surface::Cylinder(_) => (c + 1, t),
            Surface::Torus(_) => (c, t + 1),
            _ => panic!(),
        });
        assert_eq!((cyl, tor), (2, 2));
        rails_on_surfaces(&p);
        for j in &p.joints {
            let Joint::SmoothJoin { point, section, .. } = j else {
                panic!("{j:?}")
            };
            let corner = &section.curve.point(section.interval[0]);
            // A radius in from the cap's edge, and a radius down the side.
            assert!((corner.z - 1.0).abs() < 1e-12);
            assert!((point.z - 0.9).abs() < 1e-12, "{point:?}");
            let [a, z] = section.interval;
            assert!((z - a - core::f64::consts::FRAC_PI_2).abs() < 1e-9);

            assert!(section.curve.point(z).distance(*point) < 1e-12);
        }
        // Each segment's rails end where the next one's start.
        for k in 0..4 {
            let (s, t) = (&p.segments[k], &p.segments[(k + 1) % 4]);
            for side in 0..2 {
                let end = s.rails[side].curve.point(s.intervals[side][1]);
                let start = t.rails[side].curve.point(t.intervals[side][0]);
                assert!(end.distance(start) < 1e-9);
            }
        }
    }

    /// Where the caps' ends have the ball's radius their ball stands still
    /// (#1826): a patch of the ball, both its sections from the one point
    /// it touches the top at. A rectangle rounded at its corners is four
    /// cylinders and four balls.
    #[test]
    fn a_plates_corners_at_the_balls_radius_are_balls() {
        let b = rounded_plate();
        let mut top: Vec<Name> = b
            .edges()
            .map(|e| b.edge(e).unwrap())
            .filter(|e| {
                [e.start, e.end]
                    .iter()
                    .all(|&v| b.vertex(v).unwrap().point.z > 0.5)
            })
            .map(|e| e.name)
            .collect();
        top.sort();
        assert_eq!(top.len(), 8);
        let p = plan_of(&b, &top, 0.25).unwrap().remove(0);
        let balls: Vec<usize> = (0..8).filter(|&k| p.segments[k].ball).collect();
        assert_eq!((p.segments.len(), balls.len()), (8, 4));
        rails_on_surfaces(&p);
        let from = |vi: usize| match &p.joints[vi] {
            Joint::SmoothJoin { section, point, .. } => {
                (section.curve.point(section.interval[0]), *point)
            }
            j => panic!("{j:?}"),
        };
        for (k, s) in p.segments.iter().enumerate() {
            assert_eq!(matches!(s.surface, Surface::Sphere(_)), s.ball);
            assert_eq!(matches!(s.surface, Surface::Cylinder(_)), !s.ball);
            if !s.ball {
                continue;
            }
            let next = p.segments[(k + 1) % 8].edges[0];
            let ((a, start), (c, end)) = (from(s.edges[0]), from(next));
            let pole = s.rails[0].curve.point(s.intervals[0][0]);
            assert!(a.distance(c) < 1e-12 && a.distance(pole) < 1e-12);
            assert!((pole.z - 1.0).abs() < 1e-12, "{pole:?}");
            // Its rail on the wall runs between the two sections' ends.
            let rail = s.intervals[1].map(|t| s.rails[1].curve.point(t));
            assert!(rail[0].distance(start) < 1e-9 && rail[1].distance(end) < 1e-9);
        }
        // A little off the radius it isn't one, either way.
        assert!(matches!(
            plan_of(&b, &top, 0.25 + 2e-8),
            Err(Error::InvalidBlend(BlendError::RadiusTooLarge { .. }))
        ));
    }

    /// At an open chain's end the ball has no segment to hand its point on
    /// the flat face over to.
    #[test]
    fn a_ball_standing_still_at_a_chains_end_is_too_large() {
        use crate::geom::{Circle2, Frame2};
        // A 1 × 1 square, one corner a quarter arc that a sharp edge cuts
        // off half way: the arc runs on smoothly at one end only.
        let c = Point2::new(0.75, 0.75);
        let f = Frame2::new(c, Vector2::new(1.0, 0.0), true).unwrap();
        let arc = Curve2::Circle2(Circle2::new(f, 0.25).unwrap());
        let half = core::f64::consts::FRAC_PI_4;
        let line = |a: Point2, b: Point2| {
            let l = Curve2::Line2(Line2::through(a, b).unwrap());
            (l, 0.0, a.distance(b))
        };
        let (o, x) = (Point2::new(0.0, 0.0), Point2::new(1.0, 0.0));
        let b = prism(vec![
            line(o, x),
            line(x, Point2::new(1.0, 0.75)),
            (arc.clone(), 0.0, half),
            line(arc.point(half), o),
        ]);
        let edge = b
            .edges()
            .map(|e| b.edge(e).unwrap())
            .find(|e| {
                b.vertex(e.start).unwrap().point.z > 0.5
                    && matches!(b.curve(e.curve), Some(Curve::Circle(_)))
            })
            .unwrap();
        let on = b
            .edges()
            .map(|e| b.edge(e).unwrap())
            .find(|e| {
                let ends = [e.start, e.end].map(|v| b.vertex(v).unwrap().point);
                ends.iter().all(|p| p.z > 0.5 && p.x > 0.99)
            })
            .unwrap();
        let e = plan_of(&b, &[edge.name, on.name], 0.25).unwrap_err();
        assert_eq!(
            e,
            BlendError::RadiusTooLarge { edge: edge.name }.into(),
            "{e:?}"
        );
    }

    /// A 2 × 1 × 1 plate, its upright edges rounded at 0.25.
    fn rounded_plate() -> Body {
        use crate::geom::{Circle2, Frame2};
        use core::f64::consts::FRAC_PI_2;
        let p = |i: usize, d: [f64; 2]| {
            let c = [[1.75, 0.25], [1.75, 0.75], [0.25, 0.75], [0.25, 0.25]][i % 4];
            Point2::new(c[0] + 0.25 * d[0], c[1] + 0.25 * d[1])
        };
        let dirs = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]];
        let mut round = Vec::new();
        for (i, &d) in dirs.iter().enumerate() {
            let f = Frame2::new(p(i, [0.0; 2]), Vector2::new(1.0, 0.0), true).unwrap();
            let t0 = FRAC_PI_2 * (i as f64 - 1.0);
            let arc = Curve2::Circle2(Circle2::new(f, 0.25).unwrap());
            round.push((arc, t0, t0 + FRAC_PI_2));
            let (a, b) = (p(i, d), p(i + 1, d));
            let line = Curve2::Line2(Line2::through(a, b).unwrap());
            round.push((line, 0.0, a.distance(b)));
        }
        prism(round)
    }

    /// The prism 1 high over a loop of curves, each over its range.
    fn prism(round: Vec<(Curve2, f64, f64)>) -> Body {
        use crate::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, extrude};
        let segments = round
            .into_iter()
            .zip(10..)
            .map(|((curve, t0, t1), k)| Segment {
                key: SegmentKey(k),
                curve,
                t0,
                t1,
            })
            .collect();
        let profile = Profile {
            frame: Frame::WORLD,
            loops: vec![Loop {
                key: LoopKey(1),
                segments,
            }],
        };
        let profile = ValidProfile::new(profile).unwrap();
        extrude(OpKey(1), &profile, Vector3::new(0.0, 0.0, 1.0), 0.0, 1.0)
            .unwrap()
            .0
    }

    #[test]
    fn a_rim_is_one_closed_segment_and_a_split_edge_one_with_a_join() {
        let (cyl, _) = crate::primitive::cylinder(OpKey(1), 1.0, 1.0, &Rigid::IDENTITY).unwrap();
        let rim = cyl.edges().next().unwrap();
        let p = plan_of(&cyl, &[cyl.edge(rim).unwrap().name], 0.2)
            .unwrap()
            .remove(0);
        assert_eq!(p.segments.len(), 1);
        assert!(matches!(p.joints[..], [Joint::Closed]));
        rails_on_surfaces(&p);
        let mut b = block();
        let n = edge_of(&b, FaceRole::PlusX, FaceRole::PlusZ);
        let e = crate::blend::tests::edge_id(&b, n);
        let [t0, t1] = b.edge(e).unwrap().interval;
        let q = b
            .curve(b.edge(e).unwrap().curve)
            .unwrap()
            .point((t0 + t1) / 2.0);
        let (s, _) = crate::euler::semv(&mut b, OpKey(5), e, (t0 + t1) / 2.0, q).unwrap();
        crate::pcurve::fill(&mut b).unwrap();
        let halves = [b.edge(e).unwrap().name, b.edge(s.edge).unwrap().name];
        let p = plan_of(&b, &halves, 0.2).unwrap().remove(0);
        assert_eq!(p.segments.len(), 1);
        assert_eq!(p.segments[0].joins.len(), 1);
        assert!(matches!(p.joints[1], Joint::Join));
    }
}
