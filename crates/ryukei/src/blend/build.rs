//! The rebuild: each chain's plan applied to the body through Euler
//! operators, then its geometry, pcurves and tolerances.
//!
//! A blended edge is not removed: it becomes the blend's rail on its
//! other face, and only the rail on the chain's rail face is new. So an
//! open chain takes a split of the rail face's cut at each end (SEMV), and
//! a path across the rail face along the rails (MEV between segments, MEF
//! to close): the face it cuts off, which holds the blended edges, is the
//! blend face. The blended edges' vertices move along the other faces'
//! cuts and smooth edges, the stretches of the rail face's cuts beside
//! them become the end curves, and at each smooth join an edge along the
//! ball's section (MEF, or MEKR on a closed chain's strip with two loops)
//! splits the blend face between segments.
//!
//! A closed rail path goes round the blended edges' loop on the rail
//! face. Where that face has no other loop, a spur from the loop (MEV) to
//! the path's first vertex lets MEF close the path into a new face: the
//! rail face beyond the path. Otherwise a spoke to another loop of the
//! face (MEKR), split where the path starts (SEMV), lets MEF close it so
//! that the strip keeps the blended edges and the rest keeps the other
//! loops; a single MEF can't move a loop without splitting the shell. The
//! spur or spoke is removed again (KEMR). Which way the path runs decides
//! which side MEF's new face is on: with the rail face's fins on the
//! blended edges for a spur, against them for a spoke.
//!
//! Edges at plain joins, on one rail curve, are joined again (JEKV) where
//! they run the same way.
//!
//! Where chains meet, the edges between their blend faces are made first,
//! round the vertex, so that each chain's path just runs to them: a
//! triangle of sections round a ball corner, a tree of new edges for a
//! trim or a mitre ([`grow`]). Every blended edge still becomes its rail
//! on its other face, ending where that rail does; a fan of end faces is
//! joined to the rail face by small faces merged into it.

use super::Near;
use super::chain::Chain;
use super::corner::BallCorner;
use super::end::EndCurve;
use super::mitre::Mitre;
use super::plan::{Joint, Plan, Segment};
use super::spec::Spec;
use super::trim::Trim;
use crate::euler::{self, Corner};
use crate::geom::{Curve, Curve2, Line, Point3, Surface};
use crate::name::Derive;
use crate::name::{BlendRole, Name, OpKey, Role};
use crate::tol::{LINEAR_RESOLUTION, Tolerance};
use crate::topo::{
    Body, CurveId, EdgeId, EntityId, FaceId, FinId, LoopId, Pcurve, Sense, VertexId,
};
use crate::{Error, TopologyError};
use std::collections::{BTreeMap, BTreeSet};

/// What the rebuild made, for naming.
#[derive(Clone, Debug, Default)]
pub(crate) struct Made {
    pub(crate) segments: Vec<SegmentMade>,
    /// End edges: the edge, its segment, the end face (none at an open
    /// end) and the name of the vertex the blend took away there.
    pub(crate) ends: Vec<(EdgeId, usize, Option<FaceId>, Name)>,
    /// Sections: the edge, the segments either side and the name of the
    /// vertex the blend took away there.
    pub(crate) sections: Vec<(EdgeId, [usize; 2], Name)>,
    /// Vertices the blend took away, by their names, and the segments at
    /// them.
    pub(crate) replaced: Vec<(Name, Vec<usize>)>,
    /// Edges an operator renamed that keep their identity, with their
    /// names before the blend.
    pub(crate) keep: Vec<(EntityId, Name)>,
    /// Faces and edges whose geometry or boundary changed.
    pub(crate) modified: BTreeSet<EntityId>,
    pub(crate) corners: Vec<CornerMade>,
    pub(crate) trims: Vec<TrimMade>,
    pub(crate) mitres: Vec<MitreMade>,
}

/// Three chamfers mitred together.
#[derive(Clone, Debug)]
pub(crate) struct MitreMade {
    /// The name of the vertex they took away.
    pub(crate) vertex: Name,
    /// The mitres, each with the chamfered edges either side.
    pub(crate) edges: Vec<(EdgeId, [Name; 2])>,
    /// The chamfered edges.
    pub(crate) chamfers: Vec<Name>,
}

/// Two blends trimmed against each other.
#[derive(Clone, Debug)]
pub(crate) struct TrimMade {
    /// The name of the vertex the blends took away.
    pub(crate) vertex: Name,
    /// The edge where they meet.
    pub(crate) edge: EdgeId,
    /// The wide blend's end edge, and the face it ends on.
    pub(crate) end: Option<(EdgeId, FaceId)>,
    /// The blended edges, narrow then wide.
    pub(crate) edges: [Name; 2],
}

/// One corner face.
#[derive(Clone, Debug)]
pub(crate) struct CornerMade {
    pub(crate) face: FaceId,
    /// The name of the vertex the corner took away.
    pub(crate) vertex: Name,
    /// The names of the faces it touches, before the blend, sorted.
    pub(crate) faces: Vec<Name>,
    /// Its sections, each with the name of the blended edge whose blend
    /// face is on the other side.
    pub(crate) sections: Vec<(EdgeId, Name)>,
}

/// One blend face.
#[derive(Clone, Debug)]
pub(crate) struct SegmentMade {
    pub(crate) face: FaceId,
    /// The blended edges it replaces.
    pub(crate) edges: Vec<Name>,
    /// Its rails on the rail face (one) and on its other face (one per
    /// blended edge, fewer once joined).
    pub(crate) rails: [Vec<EdgeId>; 2],
    /// The names of the rail face and the other face before the blend.
    pub(crate) faces: [Name; 2],
}

/// Keys for the operators, one each, from the blend's key.
struct Keys {
    base: OpKey,
    n: u128,
}

impl Keys {
    fn next(&mut self) -> OpKey {
        self.n += 1;
        OpKey(
            Name::derive(
                self.base,
                Role::Blend(BlendRole::Vertex),
                &[Name::from_u128(u128::MAX - self.n)],
            )
            .to_u128(),
        )
    }
}

/// The plan and the topology disagree: a kernel bug, reported rather than
/// handed on.
fn inconsistent() -> Error {
    Error::Topology(TopologyError::Inconsistent)
}

fn face_of(body: &Body, fin: FinId) -> FaceId {
    body.loops[body.fins[fin].loop_].face
}

/// The fin of loop `l` that starts at `v`.
fn starting(body: &Body, l: LoopId, v: VertexId) -> Result<FinId, Error> {
    body.loop_fins(l)
        .find(|&f| body.start_of(f) == v)
        .ok_or_else(inconsistent)
}

/// The fin of one of `face`'s loops that starts at `v`.
fn starting_in(body: &Body, face: FaceId, v: VertexId) -> Result<FinId, Error> {
    body.face_loops(face)
        .find_map(|l| starting(body, l, v).ok())
        .ok_or_else(inconsistent)
}

/// The edge beside fin `f` at its end at `v`: the one before it in its
/// loop if it starts at `v`, after it if it ends there.
fn beside(body: &Body, f: FinId, v: VertexId) -> EdgeId {
    let fin = &body.fins[f];
    if body.start_of(f) == v {
        body.fins[fin.prev].edge
    } else {
        body.fins[fin.next].edge
    }
}

/// The fin of `edge` with `sense`.
fn fin_with(body: &Body, edge: EdgeId, sense: Sense) -> Result<FinId, Error> {
    body.edge_fins(edge)
        .find(|&f| body.fins[f].sense == sense)
        .ok_or_else(inconsistent)
}

/// Moves the end of `edge` at `v` to the parameter `at` of its curve.
fn move_end(body: &mut Body, edge: EdgeId, v: VertexId, at: f64) -> Result<(), Error> {
    let e = &body.edges[edge];
    let interval = if e.start == v {
        [at, e.interval[1]]
    } else {
        [e.interval[0], at]
    };
    euler::set_curve(body, edge, e.curve, interval)?;
    Ok(())
}

/// A curve and interval run one way or the other, and the affine map
/// `(c, s)` that takes the new parameter back to the old: `t = c + s t'`.
fn oriented(curve: &Curve, [a, b]: [f64; 2], along: bool) -> (Curve, [f64; 2], [f64; 2]) {
    if along {
        (curve.clone(), [a, b], [0.0, 1.0])
    } else {
        let (c, k) = curve.reversed();
        (c, [k - b, k - a], [k, -1.0])
    }
}

/// A pcurve map composed with `t = c + s t'`.
fn compose(m: [f64; 2], [c, s]: [f64; 2]) -> [f64; 2] {
    [m[0] + m[1] * c, m[1] * s]
}

/// The map from an edge's parameter to the spine's, for an edge on a
/// rail whose parameter is `rail[0] + rail[1] t` at the spine's `t`, run
/// so that the rail's parameter is `c + s t'` at the edge's `t'`.
fn spine_map(rail: [f64; 2], [c, s]: [f64; 2]) -> [f64; 2] {
    [(c - rail[0]) / rail[1], s / rail[1]]
}

/// The parameters on a pipe of a point in its section at `s`.
fn pipe_uv(pipe: &crate::geom::Pipe, s: f64, p: crate::geom::Point3) -> crate::geom::Point2 {
    let c = pipe.spine().point(s);
    let r = pipe.radius();
    let (e1, e2) = (
        (pipe.point(s, 0.0) - c) / r,
        (pipe.point(s, core::f64::consts::FRAC_PI_2) - c) / r,
    );
    let d = p - c;
    crate::geom::Point2::new(s, crate::math::atan2(d.dot(e2), d.dot(e1)))
}

/// The plain-join pieces of a segment's other rail: one interval per
/// edge, in chain order.
fn pieces(seg: &Segment) -> Vec<[f64; 2]> {
    let [a, b] = seg.intervals[1];
    let mut cuts = vec![a];
    cuts.extend(&seg.joins);
    cuts.push(b);
    cuts.windows(2).map(|w| [w[0], w[1]]).collect()
}

/// Pcurves and tolerances to settle once every chain is built.
#[derive(Default)]
struct Work {
    /// Fins with a known pcurve.
    pcurves: Vec<(FinId, Curve2, [f64; 2])>,
    /// Edges with a tolerance known from their geometry.
    tolerances: BTreeMap<EdgeId, f64>,
    /// Rails on rail faces, whose fin off the blend face gets the plan's
    /// pcurve: the edge, the pcurve and its map.
    rail_face: Vec<(EdgeId, Curve2, [f64; 2])>,
    /// Rails on rail faces whose pcurve on the blend surface is known.
    blend_side: Vec<(EdgeId, Curve2, [f64; 2])>,
    /// Vertices whose tolerance must be settled.
    vertices: BTreeSet<VertexId>,
    /// Faces the blend made, which get every missing pcurve.
    blend_faces: BTreeSet<FaceId>,
    /// Rails along a spine, with the map from the edge's parameter to the
    /// spine's (`t = a + b t'`), which is a pipe's own parameter.
    spines: BTreeMap<EdgeId, [f64; 2]>,
}

/// Applies every chain's plan to `body`.
pub(crate) fn build(
    body: &mut Body,
    key: OpKey,
    specs: &[Spec],
    chains: &[Chain],
    plans: &[Plan],
    near: &Near,
    meter: &crate::work::Meter,
) -> Result<Made, Error> {
    let (corners, trims) = (near.corners, near.trims);
    let mut keys = Keys { base: key, n: 0 };
    let mut made = Made::default();
    let mut work = Work::default();
    let mut specs = specs.to_vec();
    // Faces keep their names: corners, trims and ends split and merge
    // them on the way.
    let names: BTreeMap<FaceId, Name> = body.faces().map(|f| (f, body.faces[f].name)).collect();
    // The face each blended edge becomes a rail on: not its chain's rail
    // face.
    let mut other: BTreeMap<usize, FaceId> = BTreeMap::new();
    for chain in chains {
        for (p, &(k, _)) in chain.edges.iter().enumerate() {
            let side = chain.rail_side_at(&specs, p);
            other.insert(k, specs[k].faces[1 - side]);
        }
    }
    let mut built: Vec<CornerBuilt> = Vec::with_capacity(corners.len());
    for c in corners {
        built.push(corner_build(
            body, &mut keys, &mut specs, &other, c, &mut made,
        )?);
        work.blend_faces.insert(built.last().expect("built").face);
    }
    let mut cut: Vec<TrimBuilt> = Vec::with_capacity(trims.len());
    // A sharp edge between two trims (a gusset's side, #1816) is split by
    // the first: the second takes the piece it left, under its old name.
    let mut sharps: BTreeMap<EdgeId, (EdgeId, Name)> = BTreeMap::new();
    for t in trims {
        cut.push(trim_build(
            body,
            &mut keys,
            &mut specs,
            &other,
            t,
            &mut sharps,
            &mut made,
        )?);
    }
    let mut mitred: Vec<MitreBuilt> = Vec::with_capacity(near.mitres.len());
    for m in near.mitres {
        mitred.push(mitre_build(body, &mut keys, &mut specs, &other, m)?);
    }
    for (ci, (chain, plan)) in chains.iter().zip(plans).enumerate() {
        let ready = Ready {
            corners: &built,
            trims,
            cut: &cut,
            mitres: near.mitres,
            mitred: &mitred,
            chain: ci,
            names: &names,
        };
        chain_build(
            body, &mut keys, &mut specs, chain, plan, &ready, &mut made, &mut work,
        )?;
    }
    for (t, c) in trims.iter().zip(&cut) {
        trim_finish(body, &specs, &other, t, c, &mut made, &mut work)?;
    }
    for (m, c) in near.mitres.iter().zip(&mitred) {
        mitre_finish(body, &specs, &other, m, c, &mut made, &mut work)?;
    }
    finish(body, &work, meter)?;
    for (&f, &n) in &names {
        if body.face(f).is_some() && body.faces[f].name != n && !work.blend_faces.contains(&f) {
            made.keep.push((EntityId::Face(f), n));
        }
    }
    for s in &mut made.segments {
        s.rails[1].retain(|&e| body.edge(e).is_some());
    }
    Ok(made)
}

/// Builds one chain.
#[allow(clippy::too_many_arguments)]
fn chain_build(
    body: &mut Body,
    keys: &mut Keys,
    specs: &mut [Spec],
    chain: &Chain,
    plan: &Plan,
    near: &Ready,
    made: &mut Made,
    work: &mut Work,
) -> Result<(), Error> {
    let corners = near.corners;
    let n = chain.edges.len();
    let first_seg = made.segments.len();
    // At a switch the rail face changes (see [`Chain::switches`]): the
    // edge before is split near the vertex (SEMV), at the corner of the
    // section where the ball touches the face the two edges share. The
    // short piece is left as the section between the two segments, the
    // path before ends at the vertex and the one after starts at the
    // corner.
    let mut switched: BTreeMap<usize, (VertexId, EdgeId)> = BTreeMap::new();
    for vi in chain.switches() {
        let Joint::SmoothJoin { section, .. } = &plan.joints[vi] else {
            return Err(inconsistent());
        };
        let (k, _) = chain.edges[(vi + n - 1) % n];
        let v = chain.vertices[vi];
        let e = specs[k].edge;
        let (at_start, [t0, t1]) = (body.edges[e].start == v, body.edges[e].interval);
        let t = if at_start {
            t0 + (t1 - t0) * 1e-3
        } else {
            t1 - (t1 - t0) * 1e-3
        };
        let corner = section.curve.point(section.interval[0]);
        let (sv, _) = euler::semv(body, keys.next(), e, t, corner)?;
        let piece = if at_start {
            // The edge kept the short piece: the blend goes on with the
            // rest.
            let fins = specs[k].fins.map(|f| partner(body, f));
            specs[k].edge = sv.edge;
            specs[k].fins = fins;
            e
        } else {
            sv.edge
        };
        switched.insert(vi, (sv.vertex, piece));
        work.vertices.insert(sv.vertex);
    }
    let specs: &[Spec] = specs;
    // Each chain edge's fins on the rail face and on its other face.
    let fins: Vec<[FinId; 2]> = (0..n)
        .map(|p| {
            let (k, _) = chain.edges[p];
            let side = chain.rail_side_at(specs, p);
            [specs[k].fins[side], specs[k].fins[1 - side]]
        })
        .collect();
    // The faces' names before the blend, by the faces the edges were
    // resolved on.
    let rail_names: Vec<Name> = plan
        .segments
        .iter()
        .map(|s| near.names[&chain.rail_faces[s.edges[0]]])
        .collect();
    let other_names: Vec<Name> = plan
        .segments
        .iter()
        .map(|s| {
            let k = chain.edges[s.edges[0]].0;
            near.names[&specs[k].faces[1 - chain.rail_side_at(specs, s.edges[0])]]
        })
        .collect();
    // Ends: split the rail face's cut where its rail crosses it. At a
    // corner the rail ends where the ball touches the rail face.
    let mut end_edges: Vec<Option<(EdgeId, VertexId)>> = vec![None; chain.vertices.len()];
    let mut path_ends: Vec<Option<VertexId>> = vec![None; chain.vertices.len()];
    let mut fan_edges: Vec<Vec<(EdgeId, VertexId)>> = vec![Vec::new(); chain.vertices.len()];
    // The names of the vertices runs took away (#1786 item 2).
    let mut ran: Vec<Option<Name>> = vec![None; chain.vertices.len()];
    for (vi, joint) in plan.joints.iter().enumerate() {
        if let Joint::Corner { corner, .. } = joint {
            let c = &corners[*corner];
            let p = if vi == 0 { 0 } else { n - 1 };
            path_ends[vi] = Some(c.points[&chain.rail_faces[p]]);
            continue;
        }
        if let Joint::Trim { trim } = joint {
            let i = near.trims[*trim]
                .ends
                .iter()
                .position(|e| e.chain == near.chain && e.first == (vi == 0))
                .ok_or_else(inconsistent)?;
            path_ends[vi] = Some(near.cut[*trim].stops[i]);
            continue;
        }
        if let Joint::Fan {
            faces,
            edges,
            crossings,
            inner,
            run,
            ..
        } = joint
        {
            let v = chain.vertices[vi];
            let (w0, ends) = match run {
                Some(r) => {
                    ran[vi] = Some(body.vertices[r.vertex].name);
                    run_build(body, keys, made, v, r, faces, crossings, inner)?
                }
                None => fan_build(body, keys, made, v, faces, edges, crossings, inner)?,
            };
            path_ends[vi] = Some(w0);
            fan_edges[vi] = ends;
            continue;
        }
        if let Joint::Mitre { mitre } = joint {
            let i = near.mitres[*mitre]
                .ends
                .iter()
                .position(|e| e.chain == near.chain && e.first == (vi == 0))
                .ok_or_else(inconsistent)?;
            path_ends[vi] = Some(near.mitred[*mitre].stops[i]);
            continue;
        }
        let (Joint::End { crossings, .. } | Joint::Open { crossings, .. }) = joint else {
            continue;
        };
        let v = chain.vertices[vi];
        let p = if vi == 0 { 0 } else { n - 1 };
        let cut = beside(body, fins[p][0], v);
        // An edge cut at both ends keeps the name it had before the blend.
        let old = made
            .keep
            .iter()
            .find(|(x, _)| *x == EntityId::Edge(cut))
            .map_or(body.edges[cut].name, |&(_, n)| n);
        let starts_here = body.edges[cut].start == v;
        let x = crossings[0];
        // A capped end's crossing lies past the vertex: the cut is split
        // inside, and its far piece carried on to the crossing.
        let split = if x.capped {
            let [a, b] = body.edges[cut].interval;
            0.5 * (a + b)
        } else {
            x.at
        };
        let (s, _) = euler::semv(body, keys.next(), cut, split, x.point)?;
        let (near, far) = if starts_here {
            (cut, s.edge)
        } else {
            (s.edge, cut)
        };
        if x.capped {
            move_end(body, far, s.vertex, x.at)?;
        }
        made.keep.push((EntityId::Edge(far), old));
        made.modified.insert(EntityId::Edge(far));
        end_edges[vi] = Some((near, s.vertex));
        path_ends[vi] = Some(s.vertex);
        work.vertices.insert(s.vertex);
    }
    // The rail path on the rail face.
    let path = if chain.closed && switched.is_empty() {
        closed_path(body, keys, chain, plan, &fins)?
    } else {
        runs_path(body, keys, chain, plan, &fins, &path_ends, &switched)?
    };
    for (k, &rail) in path.rails.iter().enumerate() {
        let seg = &plan.segments[k];
        let Some((edge, map)) = rail else {
            if seg.ball {
                continue;
            }
            return Err(inconsistent());
        };
        let rail = &seg.rails[0];
        let (pc, m) = &rail.pcurve;
        work.rail_face.push((edge, pc.clone(), compose(*m, map)));
        if let Some((pc, m)) = &rail.on_blend {
            work.blend_side.push((edge, pc.clone(), compose(*m, map)));
        }
        work.tolerances.insert(edge, rail.tolerance);
        if seg.spine {
            work.spines.insert(edge, spine_map(rail.map, map));
        }
    }
    // The other faces: blended edges become their rails.
    let mut others: Vec<Vec<EdgeId>> = Vec::new();
    for seg in &plan.segments {
        let rail = &seg.rails[1];
        let parts = pieces(seg);
        let mut ids: [Option<(CurveId, [f64; 2])>; 2] = [None, None];
        let mut list = Vec::new();
        for (i, &p) in seg.edges.iter().enumerate() {
            let e = specs[chain.edges[p].0].edge;
            let along = chain.edges[p].1;
            let (curve, interval, map) = oriented(&rail.curve, parts[i], along);
            let slot = usize::from(!along);
            let (id, _) = *ids[slot].get_or_insert_with(|| (body.add_curve(curve), map));
            euler::set_curve(body, e, id, interval)?;
            let (pc, m) = &rail.pcurve;
            work.pcurves
                .push((fins[p][1], pc.clone(), compose(*m, map)));
            if let Some((pc, m)) = &rail.on_blend {
                work.pcurves
                    .push((fins[p][0], pc.clone(), compose(*m, map)));
            }
            work.tolerances.insert(e, rail.tolerance);
            if seg.spine {
                work.spines.insert(e, spine_map(rail.map, map));
            }
            made.modified
                .insert(EntityId::Face(face_of(body, fins[p][1])));
            list.push(e);
        }
        others.push(list);
    }
    // Vertices move onto the other faces' rails; cuts and smooth edges
    // follow them; the rail face's cuts beside them become end curves.
    for (vi, joint) in plan.joints.iter().enumerate() {
        let v = chain.vertices[vi];
        let old = body.vertices[v].name;
        let segs = segments_at(plan, chain, vi);
        match joint {
            Joint::End {
                crossings,
                curve,
                face,
                ..
            } => {
                let p = if vi == 0 { 0 } else { n - 1 };
                let cut = beside(body, fins[p][1], v);
                euler::set_point(body, v, crossings[1].point)?;
                move_end(body, cut, v, crossings[1].at)?;
                made.modified.insert(EntityId::Edge(cut));
                let (near, pa) = end_edges[vi].ok_or_else(inconsistent)?;
                let strip = face_of(body, fins[p][0]);
                end_curve(body, near, pa, strip, curve, work)?;
                made.ends
                    .push((near, first_seg + segs[0], Some(*face), old));
                made.modified.insert(EntityId::Face(*face));
            }
            Joint::Open { crossings, curve } => {
                // As an end, with no end face: the laminar cuts shorten,
                // and the rail face's stretch beside the vertex becomes
                // the end curve, laminar on the blend face.
                let p = if vi == 0 { 0 } else { n - 1 };
                let cut = beside(body, fins[p][1], v);
                euler::set_point(body, v, crossings[1].point)?;
                move_end(body, cut, v, crossings[1].at)?;
                made.modified.insert(EntityId::Edge(cut));
                let (near, pa) = end_edges[vi].ok_or_else(inconsistent)?;
                let strip = face_of(body, fins[p][0]);
                end_curve(body, near, pa, strip, curve, work)?;
                made.ends.push((near, first_seg + segs[0], None, old));
            }
            Joint::SmoothJoin {
                smooth, point, at, ..
            } => {
                euler::set_point(body, v, *point)?;
                move_end(body, *smooth, v, *at)?;
                made.modified.insert(EntityId::Edge(*smooth));
            }
            Joint::Join | Joint::Closed => {
                let seg = &plan.segments[segs[0]];
                let t = join_param(seg, chain, vi);
                euler::set_point(body, v, seg.rails[1].curve.point(t))?;
            }
            Joint::Corner { corner, section } => {
                // The section from the rail face's foot to the other's.
                let c = &corners[*corner];
                let p = if vi == 0 { 0 } else { n - 1 };
                let edge = c.sections[&chain.edges[p].0];
                let from = c.points[&chain.rail_faces[p]];
                let along = body.edges[edge].start == from;
                let (curve, interval, _) = oriented(&section.curve, section.interval, along);
                let id = body.add_curve(curve);
                euler::set_curve(body, edge, id, interval)?;
                continue;
            }
            Joint::Trim { .. } | Joint::Mitre { .. } => continue,
            Joint::Fan {
                faces,
                edges,
                crossings,
                curves,
                ..
            } => {
                let cut = edges[edges.len() - 1];
                euler::set_point(body, v, crossings[1].point)?;
                move_end(body, cut, v, crossings[1].at)?;
                made.modified.insert(EntityId::Edge(cut));
                let p = if vi == 0 { 0 } else { n - 1 };
                let strip = face_of(body, fins[p][0]);
                for (k, &(e, from)) in fan_edges[vi].iter().enumerate() {
                    put_curve(body, work, e, from, &curves[k], strip)?;
                    made.ends
                        .push((e, first_seg + segs[0], Some(faces[k]), old));
                    made.modified.insert(EntityId::Face(faces[k]));
                }
            }
        }
        made.replaced
            .push((old, segs.iter().map(|s| first_seg + s).collect()));
        if let Some(w) = ran[vi] {
            made.replaced
                .push((w, segs.iter().map(|s| first_seg + s).collect()));
        }
        work.vertices.insert(v);
    }
    // Sections split the strip between segments.
    for (vi, joint) in plan.joints.iter().enumerate() {
        let Joint::SmoothJoin { section, .. } = joint else {
            continue;
        };
        let v = chain.vertices[vi];
        let old = body.vertices[v].name;
        if let Some(&(corner, piece)) = switched.get(&vi) {
            // The split's short piece, from the corner to the vertex,
            // becomes the section; its old pcurves go, and the blend faces
            // get theirs.
            let along = body.edges[piece].start == corner;
            let (curve, interval, _) = oriented(&section.curve, section.interval, along);
            let c = body.add_curve(curve);
            euler::set_curve(body, piece, c, interval)?;
            for f in body.edge_fins(piece).collect::<Vec<_>>() {
                euler::set_pcurve(body, f, None)?;
            }
            let segs = segments_at(plan, chain, vi);
            made.sections
                .push((piece, [first_seg + segs[0], first_seg + segs[1]], old));
            work.vertices.insert(corner);
            continue;
        }
        let corner = path.corners[vi].ok_or_else(inconsistent)?;
        let before = (vi + n - 1) % n;
        let face = face_of(body, fins[before][0]);
        let at_vertex = starting_in(body, face, v)?;
        let at_corner = section_start(body, face, corner, at_vertex)?;
        let c = body.add_curve(section.curve.clone());
        let (from, to) = (Corner::Before(at_corner), Corner::Before(at_vertex));
        let edge = if body.fins[at_corner].loop_ == body.fins[at_vertex].loop_ {
            euler::mef(body, keys.next(), from, to, c, section.interval)?
                .0
                .edge
        } else {
            euler::mekr(body, keys.next(), from, to, c, section.interval)?
                .0
                .edge
        };
        let segs = segments_at(plan, chain, vi);
        made.sections
            .push((edge, [first_seg + segs[0], first_seg + segs[1]], old));
        work.vertices.insert(corner);
    }
    // Plain joins on one curve become one edge again.
    for (vi, joint) in plan.joints.iter().enumerate() {
        if matches!(joint, Joint::Join) {
            match euler::jekv(body, keys.next(), chain.vertices[vi]) {
                Ok(_) | Err(Error::Topology(TopologyError::NotRemovable)) => {}
                Err(e) => return Err(e),
            }
        }
    }
    // Each segment's blend face holds its first edge's fin.
    for (k, seg) in plan.segments.iter().enumerate() {
        let face = face_of(body, fins[seg.edges[0]][0]);
        let s = body.add_surface(seg.surface.clone());
        euler::set_surface(body, face, s, seg.sense)?;
        work.blend_faces.insert(face);
        made.segments.push(SegmentMade {
            face,
            edges: seg
                .edges
                .iter()
                .map(|&p| specs[chain.edges[p].0].name)
                .collect(),
            rails: [
                path.rails[k].iter().map(|r| r.0).collect(),
                others[k].clone(),
            ],
            faces: [rail_names[k], other_names[k]],
        });
    }
    Ok(())
}

/// The fin of `face` out of the path vertex `corner` that a section runs
/// from, to the start of `at_vertex`. Beside a ball that stands still two
/// path edges meet at the corner and both its sections start there, so
/// once the first has joined the path to the blended edges the loop
/// passes the corner twice: the second section starts where it cuts off
/// the ball's own strip, one blended edge and the first section.
fn section_start(
    body: &Body,
    face: FaceId,
    corner: VertexId,
    at_vertex: FinId,
) -> Result<FinId, Error> {
    let first = starting_in(body, face, corner)?;
    let l = body.fins[first].loop_;
    let mut out = body.loop_fins(l).filter(|&f| body.start_of(f) == corner);
    let (Some(f), Some(g)) = (out.next(), out.next()) else {
        return Ok(first);
    };
    if body.fins[at_vertex].loop_ != l {
        return Err(inconsistent());
    }
    [f, g]
        .into_iter()
        .find(|&f| ring(body, f, at_vertex).len() == 2 || ring(body, at_vertex, f).len() == 2)
        .ok_or_else(inconsistent)
}

/// What a corner's construction left for its chains.
struct CornerBuilt {
    /// The corner face.
    face: FaceId,
    /// The vertex where the ball touches each face.
    points: BTreeMap<FaceId, VertexId>,
    /// Each blended edge's section, by its spec.
    sections: BTreeMap<usize, EdgeId>,
}

/// The fin on the new edge beside fin `f` just after SEMV split `f`'s
/// edge.
fn partner(body: &Body, f: FinId) -> FinId {
    match body.fins[f].sense {
        Sense::Forward => body.fins[f].next,
        Sense::Reversed => body.fins[f].prev,
    }
}

/// Builds the corner face of `corner` before its chains: a triangle of
/// sections round the vertex, with a vertex where the ball touches each
/// face. Each blended edge, which becomes its rail on its `other` face,
/// must end at the vertex on that face; the chains' paths then run to the
/// vertices on their rail faces.
///
/// The vertex stays where the ball touches the face that most blended
/// edges become rails on (two, or with one each the face of the edge
/// named first), keeping those edges. The others are split near the
/// vertex (SEMV), the short pieces left as sections. With a face that no
/// blended edge becomes a rail on, a spur (MEV) from the vertex reaches
/// where the ball touches it, and MEF across that face closes the
/// triangle; otherwise MEF across the face opposite the kept edge does.
fn corner_build(
    body: &mut Body,
    keys: &mut Keys,
    specs: &mut [Spec],
    other: &BTreeMap<usize, FaceId>,
    corner: &BallCorner,
    made: &mut Made,
) -> Result<CornerBuilt, Error> {
    let v = corner.vertex;
    let vertex_name = body.vertices[v].name;
    let mut face_names: Vec<Name> = corner.faces.iter().map(|&f| body.faces[f].name).collect();
    face_names.sort();
    let others: [FaceId; 3] = corner.edges.map(|k| other[&k]);
    let count = |f: FaceId| others.iter().filter(|&&g| g == f).count();
    let (keep, star): (Vec<usize>, FaceId) =
        match corner.faces.iter().copied().find(|&f| count(f) == 2) {
            Some(x) => ((0..3).filter(|&i| others[i] == x).collect(), x),
            None => (vec![0], others[0]),
        };
    let mut points: BTreeMap<FaceId, VertexId> = BTreeMap::new();
    points.insert(star, v);
    euler::set_point(body, v, corner.foot(star))?;
    // Split the other blended edges near the vertex.
    let mut stubs: Vec<(usize, EdgeId)> = Vec::new();
    for i in (0..3).filter(|i| !keep.contains(i)) {
        let k = corner.edges[i];
        let e = specs[k].edge;
        let (at_start, [t0, t1]) = (body.edges[e].start == v, body.edges[e].interval);
        let t = if at_start {
            t0 + (t1 - t0) * 1e-3
        } else {
            t1 - (t1 - t0) * 1e-3
        };
        let (s, _) = euler::semv(body, keys.next(), e, t, corner.foot(others[i]))?;
        points.insert(others[i], s.vertex);
        if at_start {
            // The edge kept the short piece: the blend goes on with the
            // rest.
            let fins = specs[k].fins.map(|f| partner(body, f));
            specs[k].edge = s.edge;
            specs[k].fins = fins;
            stubs.push((i, e));
        } else {
            stubs.push((i, s.edge));
        }
    }
    let line = |body: &mut Body, a: VertexId, b: VertexId| -> Result<(CurveId, f64), Error> {
        let (p, q) = (body.vertices[a].point, body.vertices[b].point);
        let c = body.add_curve(Curve::Line(Line::through(p, q)?));
        Ok((c, p.distance(q)))
    };
    // A blended edge's fin on `face`, which stays off the triangle.
    let outside = |body: &Body, specs: &[Spec], face: FaceId| -> Result<FinId, Error> {
        corner
            .edges
            .iter()
            .flat_map(|&k| specs[k].fins)
            .find(|&f| face_of(body, f) == face)
            .ok_or_else(inconsistent)
    };
    let (across, from, to) = match corner.faces.iter().copied().find(|&f| count(f) == 0) {
        Some(z) => {
            let at = starting_in(body, z, v)?;
            let (c, len) = {
                let p = body.vertices[v].point;
                let q = corner.foot(z);
                let c = body.add_curve(Curve::Line(Line::through(p, q)?));
                (c, p.distance(q))
            };
            let (spur, _) = euler::mev(
                body,
                keys.next(),
                Corner::Before(at),
                corner.foot(z),
                c,
                [0.0, len],
            )?;
            points.insert(z, spur.vertex);
            // The split edge's vertex on z.
            let (i, _) = stubs[0];
            let w = points[&others[i]];
            (z, spur.vertex, w)
        }
        None => {
            let kept = specs[corner.edges[keep[0]]].faces;
            let opposite = corner
                .faces
                .iter()
                .copied()
                .find(|f| !kept.contains(f))
                .ok_or_else(inconsistent)?;
            let [(i, _), (j, _)] = stubs[..] else {
                return Err(inconsistent());
            };
            (opposite, points[&others[i]], points[&others[j]])
        }
    };
    let far = outside(body, specs, across)?;
    euler::start_loop_at(body, far)?;
    let a = starting_in(body, across, from)?;
    let b = starting_in(body, across, to)?;
    let (c, len) = line(body, from, to)?;
    let (m, _) = euler::mef(
        body,
        keys.next(),
        Corner::Before(a),
        Corner::Before(b),
        c,
        [0.0, len],
    )?;
    let kept = face_of(body, far);
    let face = if m.faces[0] == kept {
        m.faces[1]
    } else {
        m.faces[0]
    };
    // Each blended edge's section joins the vertices on its two faces.
    let mut sections: BTreeMap<usize, EdgeId> = BTreeMap::new();
    let fins: Vec<FinId> = body
        .face_loops(face)
        .flat_map(|l| body.loop_fins(l).collect::<Vec<_>>())
        .collect();
    for &k in &corner.edges {
        let ends = specs[k].faces.map(|f| points[&f]);
        let edge = fins
            .iter()
            .map(|&f| body.fins[f].edge)
            .find(|&e| {
                let ed = &body.edges[e];
                (ed.start == ends[0] && ed.end == ends[1])
                    || (ed.start == ends[1] && ed.end == ends[0])
            })
            .ok_or_else(inconsistent)?;
        sections.insert(k, edge);
    }
    let surface = body.add_surface(corner.surface.clone());
    euler::set_surface(body, face, surface, corner.sense)?;
    made.corners.push(CornerMade {
        face,
        vertex: vertex_name,
        faces: face_names,
        sections: corner
            .edges
            .iter()
            .map(|&k| (sections[&k], specs[k].name))
            .collect(),
    });
    Ok(CornerBuilt {
        face,
        points,
        sections,
    })
}

/// The fins of a loop from `from` up to, not including, `to`.
fn ring(body: &Body, from: FinId, to: FinId) -> Vec<FinId> {
    let mut out = vec![from];
    let mut f = body.fins[from].next;
    while f != to && f != from {
        out.push(f);
        f = body.fins[f].next;
    }
    out
}

/// What a chain needs of the corners, trims and mitres built before it.
struct Ready<'a> {
    corners: &'a [CornerBuilt],
    trims: &'a [Trim],
    cut: &'a [TrimBuilt],
    mitres: &'a [Mitre],
    mitred: &'a [MitreBuilt],
    /// The chain's index.
    chain: usize,
    /// The faces' names before the blend.
    names: &'a BTreeMap<FaceId, Name>,
}

/// A tree of new edges to grow round a vertex: where its vertices go,
/// its edges (their ends, and the faces either side of each), and the
/// vertex's edges, each with the tree vertex it must end at and, for an
/// edge that keeps its curve, its parameter there.
struct Tree {
    points: Vec<Point3>,
    edges: Vec<([usize; 2], [FaceId; 2])>,
    attach: Vec<(EdgeId, usize, Option<f64>)>,
}

/// What [`grow`] made: the tree's vertices and edges, and each of the
/// vertex's edges as it now is (its long piece, after splits).
struct Grown {
    vertices: Vec<VertexId>,
    edges: Vec<EdgeId>,
    moved: Vec<EdgeId>,
}

/// Grows `tree` round `v`. Each tree edge lies between the faces of one
/// of the vertex's edges, and is a piece split off it near the vertex
/// (SEMV), or lies inside one face, a spur (MEV). The vertex itself
/// becomes the tree vertex from which every edge's pieces run in one
/// line to where it must end.
fn grow(body: &mut Body, keys: &mut Keys, v: VertexId, tree: &Tree) -> Result<Grown, Error> {
    let faces = |body: &Body, e: EdgeId| -> BTreeSet<FaceId> {
        body.edge_fins(e).map(|f| face_of(body, f)).collect()
    };
    // Each tree edge's source: the attached edge it is split from, or a
    // spur in one face.
    let mut source: Vec<Result<usize, FaceId>> = Vec::with_capacity(tree.edges.len());
    for &(_, [a, b]) in &tree.edges {
        if a == b {
            source.push(Err(a));
            continue;
        }
        let set: BTreeSet<FaceId> = [a, b].into();
        let i = tree
            .attach
            .iter()
            .position(|&(e, _, _)| faces(body, e) == set)
            .ok_or_else(inconsistent)?;
        source.push(Ok(i));
    }
    let n = tree.points.len();
    // The tree edges from `r` to `a`, in order, and the vertices passed.
    let path = |r: usize, a: usize| -> (Vec<usize>, Vec<usize>) {
        let mut parent: Vec<Option<(usize, usize)>> = vec![None; n];
        let mut seen = vec![false; n];
        let mut queue = std::collections::VecDeque::from([r]);
        seen[r] = true;
        while let Some(u) = queue.pop_front() {
            for (j, &([x, y], _)) in tree.edges.iter().enumerate() {
                let w = if x == u {
                    y
                } else if y == u {
                    x
                } else {
                    continue;
                };
                if !seen[w] {
                    seen[w] = true;
                    parent[w] = Some((u, j));
                    queue.push_back(w);
                }
            }
        }
        let (mut edges, mut verts) = (Vec::new(), vec![a]);
        let mut u = a;
        while let Some((p, j)) = parent[u] {
            edges.push(j);
            verts.push(p);
            u = p;
        }
        edges.reverse();
        verts.reverse();
        (edges, verts)
    };
    let fits = |r: usize| {
        tree.attach.iter().enumerate().all(|(i, &(_, a, _))| {
            let (p, _) = path(r, a);
            p.iter().all(|&j| source[j] == Ok(i))
                && (0..tree.edges.len())
                    .filter(|&j| source[j] == Ok(i))
                    .all(|j| p.contains(&j))
        })
    };
    let root = (0..n).find(|&r| fits(r)).ok_or_else(inconsistent)?;
    let mut ids: Vec<Option<VertexId>> = vec![None; n];
    ids[root] = Some(v);
    let mut edge_ids: Vec<Option<EdgeId>> = vec![None; tree.edges.len()];
    let mut moved = Vec::with_capacity(tree.attach.len());
    for &(e, a, param) in &tree.attach {
        let (edges, verts) = path(root, a);
        let ed = &body.edges[e];
        let at_start = ed.start == v;
        let [t0, t1] = ed.interval;
        let (tv, tfar) = if at_start { (t0, t1) } else { (t1, t0) };
        if edges.is_empty() {
            if let Some(t) = param {
                move_end(body, e, v, t)?;
            }
            moved.push(e);
            continue;
        }
        let tf = param.unwrap_or(tv + (tfar - tv) * 1e-3);
        let k = edges.len();
        let (mut cur, mut prev) = (e, v);
        for (step, &j) in edges.iter().enumerate() {
            let u = verts[step + 1];
            let t = tv + (tf - tv) * (step + 1) as f64 / k as f64;
            let near_start = body.edges[cur].start == prev;
            let (sp, _) = euler::semv(body, keys.next(), cur, t, tree.points[u])?;
            let (stub, rest) = if near_start {
                (cur, sp.edge)
            } else {
                (sp.edge, cur)
            };
            edge_ids[j] = Some(stub);
            ids[u] = Some(sp.vertex);
            (cur, prev) = (rest, sp.vertex);
        }
        moved.push(cur);
    }
    // Spurs, out from the root.
    let mut order: Vec<usize> = (0..tree.edges.len()).collect();
    order.sort_by_key(|&j| {
        let [x, y] = tree.edges[j].0;
        path(root, x).0.len().min(path(root, y).0.len())
    });
    for j in order {
        let Err(face) = source[j] else {
            continue;
        };
        let [x, y] = tree.edges[j].0;
        let (from, to) = if ids[x].is_some() { (x, y) } else { (y, x) };
        let fv = ids[from].ok_or_else(inconsistent)?;
        let at = starting_in(body, face, fv)?;
        let (p, q) = (tree.points[from], tree.points[to]);
        let c = body.add_curve(Curve::Line(Line::through(p, q)?));
        let (m, _) = euler::mev(
            body,
            keys.next(),
            Corner::Before(at),
            q,
            c,
            [0.0, p.distance(q)],
        )?;
        ids[to] = Some(m.vertex);
        edge_ids[j] = Some(m.edge);
    }
    euler::set_point(body, v, tree.points[root])?;
    Ok(Grown {
        vertices: ids
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .ok_or_else(inconsistent)?,
        edges: edge_ids
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .ok_or_else(inconsistent)?,
        moved,
    })
}

/// A spec's edge moved to its long piece: its fins there.
fn remap(body: &Body, spec: &mut Spec, edge: EdgeId) -> Result<(), Error> {
    if spec.edge == edge {
        return Ok(());
    }
    spec.edge = edge;
    spec.fins = [
        fin_with(body, edge, Sense::Forward)?,
        fin_with(body, edge, Sense::Reversed)?,
    ];
    Ok(())
}

/// What a trim's construction left for its chains.
struct TrimBuilt {
    /// The trim curve's ends, and the end curve's far end.
    vertices: Vec<VertexId>,
    /// The trim curve's edge, and the end curve's.
    edges: Vec<EdgeId>,
    /// Where each blend's path on its rail face ends: narrow, wide.
    stops: [VertexId; 2],
    /// The name of the vertex the blends take away.
    name: Name,
}

/// Builds the edges where two blends will meet before their chains: the
/// trim curve between them and the wide blend's end curve, as a tree
/// round the vertex (see [`grow`]); each blended edge ends where its
/// blend's rail on its other face does, the sharp edge where it is now
/// cut off.
fn trim_build(
    body: &mut Body,
    keys: &mut Keys,
    specs: &mut [Spec],
    other: &BTreeMap<usize, FaceId>,
    t: &Trim,
    sharps: &mut BTreeMap<EdgeId, (EdgeId, Name)>,
    made: &mut Made,
) -> Result<TrimBuilt, Error> {
    let [n, w] = &t.ends;
    let (sharp, sharp_name) = sharps
        .get(&t.sharp)
        .copied()
        .unwrap_or((t.sharp, body.edges[t.sharp].name));
    let rail = |k: usize| -> FaceId {
        let f = specs[k].faces;
        if f[0] == other[&k] { f[1] } else { f[0] }
    };
    let (rn, rw) = (rail(n.spec), rail(w.spec));
    let mut points = vec![t.q, t.p];
    let mut edges = vec![([0, 1], [rn, rw])];
    if let Some((_, g)) = &t.end {
        points.push(*g);
        edges.push(([1, 2], [rw, n.face]));
    }
    let last = points.len() - 1;
    let at = |k: usize, far: usize| if other[&k] == t.shared { 0 } else { far };
    let tree = Tree {
        points,
        edges,
        attach: vec![
            (specs[n.spec].edge, at(n.spec, 1), None),
            (specs[w.spec].edge, at(w.spec, last), None),
            (sharp, last, Some(t.at)),
        ],
    };
    let name = body.vertices[t.vertex].name;
    let g = grow(body, keys, t.vertex, &tree)?;
    remap(body, &mut specs[n.spec], g.moved[0])?;
    remap(body, &mut specs[w.spec], g.moved[1])?;
    sharps.insert(t.sharp, (g.moved[2], sharp_name));
    made.keep.retain(|&(e, _)| e != EntityId::Edge(sharp));
    made.keep.push((EntityId::Edge(g.moved[2]), sharp_name));
    made.modified.insert(EntityId::Edge(g.moved[2]));
    let stop = |r: FaceId, far: usize| g.vertices[if r == t.shared { 0 } else { far }];
    Ok(TrimBuilt {
        stops: [stop(rn, 1), stop(rw, last)],
        name,
        vertices: g.vertices,
        edges: g.edges,
    })
}

/// Puts a trim's curves on its edges once both chains are built: the
/// trim curve between the two blend faces, the end curve between the wide
/// one and the narrow one's other face.
fn trim_finish(
    body: &mut Body,
    specs: &[Spec],
    other: &BTreeMap<usize, FaceId>,
    t: &Trim,
    c: &TrimBuilt,
    made: &mut Made,
    work: &mut Work,
) -> Result<(), Error> {
    let [n, w] = &t.ends;
    let (fn_, fw) = (
        blend_face(body, specs, other, n.spec),
        blend_face(body, specs, other, w.spec),
    );
    put_curve(body, work, c.edges[0], c.vertices[0], &t.curve, fn_)?;
    let mut end = None;
    if let Some((e, _)) = &t.end {
        put_curve(body, work, c.edges[1], c.vertices[1], e, fw)?;
        end = Some((c.edges[1], n.face));
        made.modified.insert(EntityId::Face(n.face));
    }
    work.vertices.extend(c.vertices.iter().copied());
    made.trims.push(TrimMade {
        vertex: c.name,
        edge: c.edges[0],
        end,
        edges: [specs[n.spec].name, specs[w.spec].name],
    });
    Ok(())
}

/// What a mitre's construction left for its chains.
struct MitreBuilt {
    /// The mitres' edges, in the order of the mitre's curves.
    edges: Vec<EdgeId>,
    /// Where each mitre starts, at the crossing of the rails.
    starts: Vec<VertexId>,
    /// Where each chain's path on its rail face ends, in the order of the
    /// mitre's ends.
    stops: Vec<VertexId>,
    /// The vertex the chamfers take away, and the tree's vertices.
    name: Name,
    vertices: Vec<VertexId>,
}

/// Builds a mitre's edges before its chains: a star from the point all
/// three chamfers share to where each pair's rails cross, as a tree round
/// the vertex (see [`grow`]); each chamfered edge ends at the crossing on
/// the face it becomes a rail on.
fn mitre_build(
    body: &mut Body,
    keys: &mut Keys,
    specs: &mut [Spec],
    other: &BTreeMap<usize, FaceId>,
    m: &Mitre,
) -> Result<MitreBuilt, Error> {
    let rail = |k: usize| -> FaceId {
        let f = specs[k].faces;
        if f[0] == other[&k] { f[1] } else { f[0] }
    };
    // Tree vertices: the point, then the crossing on each face.
    let mut points = vec![m.point];
    points.extend(m.q);
    let index = |f: FaceId| 1 + m.faces.iter().position(|&x| x == f).expect("a face");
    let edges: Vec<([usize; 2], [FaceId; 2])> = m
        .curves
        .iter()
        .enumerate()
        .map(|(x, (_, [i, j]))| ([1 + x, 0], [rail(m.ends[*i].spec), rail(m.ends[*j].spec)]))
        .collect();
    let attach: Vec<(EdgeId, usize, Option<f64>)> = m
        .ends
        .iter()
        .map(|e| (specs[e.spec].edge, index(other[&e.spec]), None))
        .collect();
    let name = body.vertices[m.vertex].name;
    let g = grow(
        body,
        keys,
        m.vertex,
        &Tree {
            points,
            edges,
            attach,
        },
    )?;
    let stops = m
        .ends
        .iter()
        .map(|e| g.vertices[index(rail(e.spec))])
        .collect();
    for (i, e) in m.ends.iter().enumerate() {
        remap(body, &mut specs[e.spec], g.moved[i])?;
    }
    Ok(MitreBuilt {
        edges: g.edges,
        starts: (1..=3).map(|x| g.vertices[x]).collect(),
        stops,
        name,
        vertices: g.vertices,
    })
}

/// Puts the mitres' curves on their edges once the chains are built.
fn mitre_finish(
    body: &mut Body,
    specs: &[Spec],
    other: &BTreeMap<usize, FaceId>,
    m: &Mitre,
    c: &MitreBuilt,
    made: &mut Made,
    work: &mut Work,
) -> Result<(), Error> {
    let mut edges = Vec::with_capacity(3);
    for (x, (curve, [i, _])) in m.curves.iter().enumerate() {
        let first = blend_face(body, specs, other, m.ends[*i].spec);
        put_curve(body, work, c.edges[x], c.starts[x], curve, first)?;
        let [i, j] = m.curves[x].1;
        edges.push((
            c.edges[x],
            [specs[m.ends[i].spec].name, specs[m.ends[j].spec].name],
        ));
    }
    work.vertices.extend(c.vertices.iter().copied());
    made.mitres.push(MitreMade {
        vertex: c.name,
        edges,
        chamfers: m.ends.iter().map(|e| specs[e.spec].name).collect(),
    });
    Ok(())
}

/// A blend face: where its blended edge's fin on its rail face went.
fn blend_face(body: &Body, specs: &[Spec], other: &BTreeMap<usize, FaceId>, k: usize) -> FaceId {
    let side = usize::from(specs[k].faces[0] == other[&k]);
    face_of(body, specs[k].fins[side])
}

/// Puts `curve` on `edge`, run from `from`, with its pcurves: its first
/// on the fin on face `first`, its second on the other.
fn put_curve(
    body: &mut Body,
    work: &mut Work,
    edge: EdgeId,
    from: VertexId,
    curve: &EndCurve,
    first: FaceId,
) -> Result<(), Error> {
    let along = body.edges[edge].start == from;
    let (cv, interval, map) = oriented(&curve.curve, curve.interval, along);
    let id = body.add_curve(cv);
    euler::set_curve(body, edge, id, interval)?;
    work.tolerances.insert(edge, curve.tolerance);
    let fins: Vec<FinId> = body.edge_fins(edge).collect();
    for f in fins {
        let k = usize::from(face_of(body, f) != first);
        let (pc, m) = &curve.pcurves[k];
        work.pcurves.push((f, pc.clone(), compose(*m, map)));
    }
    Ok(())
}

/// The start of an end at a vertex of more edges: splits the rail
/// face's cut and each edge between the end faces where the blend
/// crosses them (SEMV), cuts a triangle off each end face but the last
/// round the vertex (MEF) and merges it into the rail face (KEF), so the
/// rail face reaches every end face. Returns the vertex where the rail
/// path ends, and the edges for the end curves, each with the vertex it
/// starts at; the last runs to the vertex, which then moves along the
/// other face's cut.
#[allow(clippy::too_many_arguments)]
fn fan_build(
    body: &mut Body,
    keys: &mut Keys,
    made: &mut Made,
    v: VertexId,
    faces: &[FaceId],
    edges: &[EdgeId],
    crossings: &[super::end::Crossing; 2],
    inner: &[(f64, Point3)],
) -> Result<(VertexId, Vec<(EdgeId, VertexId)>), Error> {
    let m = faces.len();
    // Split near the vertex: the stubs, the far pieces, the new vertices.
    let mut stubs = Vec::with_capacity(m);
    let mut far = Vec::with_capacity(m);
    let mut ws = Vec::with_capacity(m);
    let cuts: Vec<(EdgeId, f64, Point3)> =
        core::iter::once((edges[0], crossings[0].at, crossings[0].point))
            .chain(edges[1..m].iter().zip(inner).map(|(&g, &(t, p))| (g, t, p)))
            .collect();
    for (g, t, p) in cuts {
        let old = made
            .keep
            .iter()
            .find(|(x, _)| *x == EntityId::Edge(g))
            .map_or(body.edges[g].name, |&(_, n)| n);
        let starts_here = body.edges[g].start == v;
        let (s, _) = euler::semv(body, keys.next(), g, t, p)?;
        let (stub, rest) = if starts_here {
            (g, s.edge)
        } else {
            (s.edge, g)
        };
        made.keep.push((EntityId::Edge(rest), old));
        made.modified.insert(EntityId::Edge(rest));
        stubs.push(stub);
        far.push(rest);
        ws.push(s.vertex);
    }
    // A triangle off each end face but the last, merged into the rail
    // face across the stub before it.
    let mut ends = Vec::with_capacity(m);
    for k in 0..m - 1 {
        let face = faces[k];
        let old = body.faces[face].name;
        let keep = body
            .edge_fins(far[k + 1])
            .find(|&f| face_of(body, f) == face)
            .ok_or_else(inconsistent)?;
        euler::start_loop_at(body, keep)?;
        let a = starting_in(body, face, ws[k])?;
        let b = starting_in(body, face, ws[k + 1])?;
        let (p, q) = (body.vertices[ws[k]].point, body.vertices[ws[k + 1]].point);
        let c = body.add_curve(Curve::Line(Line::through(p, q)?));
        let (mf, _) = euler::mef(
            body,
            keys.next(),
            Corner::Before(a),
            Corner::Before(b),
            c,
            [0.0, p.distance(q)],
        )?;
        made.keep.push((EntityId::Face(face), old));
        euler::kef(body, keys.next(), stubs[k])?;
        ends.push((mf.edge, ws[k]));
    }
    ends.push((stubs[m - 1], ws[m - 1]));
    Ok((ws[0], ends))
}

/// The start of a fan whose rail face's cut ran on past its far end
/// (#1786 item 2): the end faces are `faces`, the face past the run and
/// the end face, and the vertex between them goes. Splits the edge the
/// cut ran on into where the rail crosses it, and the smooth edge where
/// the blend crosses it (SEMV); cuts the triangle between them off the
/// face past the run (MEF) and merges it into the rail face (KEF); then
/// cuts the run's vertex off the rail face from the vertex to the smooth
/// edge's split (MEF), merges that into the end face (KEF), and takes the
/// smooth edge's stub and the run's vertex away (KEV). So the rail face
/// reaches both end faces from the vertex, as at a fan. Returns what
/// [`fan_build`] does.
#[allow(clippy::too_many_arguments)]
fn run_build(
    body: &mut Body,
    keys: &mut Keys,
    made: &mut Made,
    v: VertexId,
    run: &super::chain::Run,
    faces: &[FaceId],
    crossings: &[super::end::Crossing; 2],
    inner: &[(f64, Point3)],
) -> Result<(VertexId, Vec<(EdgeId, VertexId)>), Error> {
    let w = run.vertex;
    let [(tp, p)] = inner[..] else {
        return Err(inconsistent());
    };
    let mut split = |body: &mut Body, made: &mut Made, g: EdgeId, t: f64, at: Point3| {
        let old = made
            .keep
            .iter()
            .find(|(x, _)| *x == EntityId::Edge(g))
            .map_or(body.edges[g].name, |&(_, n)| n);
        let starts_here = body.edges[g].start == w;
        let (s, _) = euler::semv(body, keys.next(), g, t, at)?;
        let (stub, rest) = if starts_here {
            (g, s.edge)
        } else {
            (s.edge, g)
        };
        made.keep.push((EntityId::Edge(rest), old));
        made.modified.insert(EntityId::Edge(rest));
        Ok::<_, Error>((stub, rest, s.vertex))
    };
    let (next_stub, next_rest, x0) =
        split(body, made, run.next, crossings[0].at, crossings[0].point)?;
    let (smooth_stub, _, pv) = split(body, made, run.smooth, tp, p)?;
    let line = |body: &mut Body, a: VertexId, b: VertexId| -> Result<(CurveId, f64), Error> {
        let (p, q) = (body.vertices[a].point, body.vertices[b].point);
        Ok((
            body.add_curve(Curve::Line(Line::through(p, q)?)),
            p.distance(q),
        ))
    };
    // The triangle off the face past the run, into the rail face.
    let past = faces[0];
    let old = body.faces[past].name;
    let keep = body
        .edge_fins(next_rest)
        .find(|&f| face_of(body, f) == past)
        .ok_or_else(inconsistent)?;
    euler::start_loop_at(body, keep)?;
    let a = starting_in(body, past, x0)?;
    let b = starting_in(body, past, pv)?;
    let (c, len) = line(body, x0, pv)?;
    let (across, _) = euler::mef(
        body,
        keys.next(),
        Corner::Before(a),
        Corner::Before(b),
        c,
        [0.0, len],
    )?;
    made.keep.push((EntityId::Face(past), old));
    let rail = body
        .edge_fins(next_stub)
        .map(|f| face_of(body, f))
        .find(|&f| f != past && f != across.face)
        .ok_or_else(inconsistent)?;
    let rail_old = body.faces[rail].name;
    euler::kef(body, keys.next(), next_stub)?;
    made.keep.push((EntityId::Face(rail), rail_old));
    // The run's vertex off the rail face, into the end face.
    let end = faces[1];
    let end_old = body.faces[end].name;
    let keep = body
        .edge_fins(across.edge)
        .find(|&f| face_of(body, f) != past)
        .ok_or_else(inconsistent)?;
    euler::start_loop_at(body, keep)?;
    let rail = face_of(body, keep);
    let a = starting_in(body, rail, v)?;
    let b = starting_in(body, rail, pv)?;
    let (c, len) = line(body, v, pv)?;
    let (last, _) = euler::mef(
        body,
        keys.next(),
        Corner::Before(a),
        Corner::Before(b),
        c,
        [0.0, len],
    )?;
    made.keep.push((EntityId::Face(rail), rail_old));
    euler::kef(body, keys.next(), run.cut)?;
    made.keep.push((EntityId::Face(end), end_old));
    euler::kev(body, smooth_stub, w)?;
    Ok((x0, vec![(across.edge, x0), (last.edge, pv)]))
}

/// The segments meeting at chain vertex `vi`: the one before it and the
/// one after (one when they are the same, or at an end).
fn segments_at(plan: &Plan, chain: &Chain, vi: usize) -> Vec<usize> {
    let n = chain.edges.len();
    let holds = |p: usize| {
        plan.segments
            .iter()
            .position(|s| s.edges.contains(&p))
            .expect("every edge in a segment")
    };
    let after = (vi < n || chain.closed).then(|| holds(vi % n));
    let before = (vi > 0 || chain.closed).then(|| holds((vi + n - 1) % n));
    let mut out: Vec<usize> = before.into_iter().chain(after).collect();
    out.dedup();
    if out.len() == 2 && out[0] == out[1] {
        out.pop();
    }
    out
}

/// The other rail's parameter where chain vertex `vi` goes: a plain
/// join's, or the start of a closed segment.
fn join_param(seg: &Segment, chain: &Chain, vi: usize) -> f64 {
    let n = chain.edges.len();
    match seg.edges.iter().position(|&p| p == vi % n) {
        Some(i) if i > 0 => seg.joins[i - 1],
        _ => seg.intervals[1][0],
    }
}

/// A path edge and the map from its parameter back to its rail's.
type RailEdge = (EdgeId, [f64; 2]);

/// The rail face's path: its edges (one per segment, with the map from
/// the edge's parameter back to the rail's, and none for a ball that
/// stands still) and the vertices at smooth joins, one for both of such a
/// ball's.
struct Path {
    rails: Vec<Option<RailEdge>>,
    corners: Vec<Option<VertexId>>,
}

/// The path of a chain whose rail face changes, or of an open one: one
/// open path a run of segments sharing a rail face, each on that face.
/// A run starts at the chain's first end or a switch's corner and ends at
/// the next switch's vertex or the chain's last end; round a closed chain
/// the runs go from switch to switch.
fn runs_path(
    body: &mut Body,
    keys: &mut Keys,
    chain: &Chain,
    plan: &Plan,
    fins: &[[FinId; 2]],
    path_ends: &[Option<VertexId>],
    switched: &BTreeMap<usize, (VertexId, EdgeId)>,
) -> Result<Path, Error> {
    let nseg = plan.segments.len();
    let at_switch: Vec<usize> = switched
        .keys()
        .map(|&vi| {
            plan.segments
                .iter()
                .position(|s| s.edges[0] == vi)
                .ok_or_else(inconsistent)
        })
        .collect::<Result<_, _>>()?;
    let mut starts = at_switch.clone();
    if !chain.closed && starts.first() != Some(&0) {
        starts.insert(0, 0);
    }
    let mut rails: Vec<Option<RailEdge>> = vec![None; nseg];
    let mut corners = vec![None; chain.vertices.len()];
    for (r, &first) in starts.iter().enumerate() {
        let next = starts.get(r + 1).copied();
        let count = match (next, chain.closed) {
            (Some(g), _) => g - first,
            (None, false) => nseg - first,
            (None, true) => nseg - first + starts[0],
        };
        let segs: Vec<usize> = (0..count).map(|i| (first + i) % nseg).collect();
        let vertex_of = |s: usize| plan.segments[s].edges[0];
        let from = if !chain.closed && first == 0 {
            path_ends[0]
        } else {
            Some(switched[&vertex_of(first)].0)
        };
        let to = match (next, chain.closed) {
            (None, false) => path_ends[chain.vertices.len() - 1],
            (Some(g), _) => Some(chain.vertices[vertex_of(g)]),
            (None, true) => Some(chain.vertices[vertex_of(starts[0])]),
        };
        let made = open_path(body, keys, plan, &segs, fins, [from, to], &mut corners)?;
        for (&s, rail) in segs.iter().zip(made) {
            rails[s] = rail;
        }
    }
    Ok(Path { rails, corners })
}

/// An open chain's path over the run of segments `segs`, which share a
/// rail face: from `ends[0]` (the crossing at the chain's first end, or a
/// switch's corner) to `ends[1]` (the crossing at its last, or the next
/// switch's vertex). Each path vertex between segments goes in
/// `corners`, by the chain vertex the next segment starts at.
fn open_path(
    body: &mut Body,
    keys: &mut Keys,
    plan: &Plan,
    segs: &[usize],
    fins: &[[FinId; 2]],
    ends: [Option<VertexId>; 2],
    corners: &mut [Option<VertexId>],
) -> Result<Vec<Option<RailEdge>>, Error> {
    let start = ends[0].ok_or_else(inconsistent)?;
    let stop = ends[1].ok_or_else(inconsistent)?;
    let strip = fins[plan.segments[segs[0]].edges[0]][0];
    let l = body.fins[strip].loop_;
    let mut at = Corner::Before(starting(body, l, start)?);
    let mut rails = Vec::new();
    for (i, &k) in segs.iter().enumerate() {
        let seg = &plan.segments[k];
        if seg.ball {
            // Never a run's last (see [`super::plan::partials`]).
            let next = *segs.get(i + 1).ok_or_else(inconsistent)?;
            corners[plan.segments[next].edges[0]] = corners[seg.edges[0]];
            rails.push(None);
            continue;
        }
        let rail = &seg.rails[0];
        let c = body.add_curve(rail.curve.clone());
        let interval = seg.intervals[0];
        if i + 1 == segs.len() {
            let l = match at {
                Corner::Before(f) => body.fins[f].loop_,
                Corner::Lone(l) => l,
            };
            let into = starting(body, l, stop)?;
            // The face's other loops stay with the side holding the loop's
            // first fin: the side away from the blended edges.
            let Corner::Before(from) = at else {
                return Err(inconsistent());
            };
            let far = if ring(body, into, from).contains(&strip) {
                from
            } else {
                into
            };
            euler::start_loop_at(body, far)?;
            let to = Corner::Before(into);
            let (m, _) = euler::mef(body, keys.next(), at, to, c, interval)?;
            rails.push(Some((m.edge, [0.0, 1.0])));
        } else {
            let p = rail.curve.point(interval[1]);
            let (m, _) = euler::mev(body, keys.next(), at, p, c, interval)?;
            rails.push(Some((m.edge, [0.0, 1.0])));
            corners[plan.segments[segs[i + 1]].edges[0]] = Some(m.vertex);
            at = Corner::Before(m.fins[1]);
        }
    }
    Ok(rails)
}

/// A closed chain's path, round the blended edges' loop on the rail face.
fn closed_path(
    body: &mut Body,
    keys: &mut Keys,
    chain: &Chain,
    plan: &Plan,
    fins: &[[FinId; 2]],
) -> Result<Path, Error> {
    let l = body.fins[fins[0][0]].loop_;
    let face = body.loops[l].face;
    let other = body.face_loops(face).find(|&x| x != l);
    // The rail face's fins run with the chain or against it.
    let with = (body.fins[fins[0][0]].sense == Sense::Forward) == chain.edges[0].1;
    let along = if other.is_none() { with } else { !with };
    let k = plan.segments.len();
    let order: Vec<usize> = if along {
        (0..k).collect()
    } else {
        (0..k).rev().collect()
    };
    // Each path edge: its segment, curve, interval and map back. A ball
    // that stands still has none.
    let edges: Vec<(usize, Curve, [f64; 2], [f64; 2])> = order
        .iter()
        .filter(|&&s| !plan.segments[s].ball)
        .map(|&s| {
            let seg = &plan.segments[s];
            let (c, i, m) = oriented(&seg.rails[0].curve, seg.intervals[0], along);
            (s, c, i, m)
        })
        .collect();
    let start = |j: usize| edges[j].1.point(edges[j].2[0]);
    let v0 = chain.vertices[0];
    let f0 = starting(body, l, v0)?;
    let p0 = body.vertices[v0].point;
    let spoke_line = |b: &mut Body, q: crate::geom::Point3| -> Result<(CurveId, f64), Error> {
        let line = Line::through(p0, q)?;
        Ok((b.add_curve(Curve::Line(line)), p0.distance(q)))
    };
    let mut made_rails: Vec<(usize, EdgeId, [f64; 2])> = Vec::new();
    let mut vertices: Vec<VertexId> = Vec::new();
    // The first path vertex, with the corner the path leaves it by, and
    // the corner the closing edge arrives at.
    let (mut at, close_to, temporary) = match other {
        None => {
            let (c, len) = spoke_line(body, start(0))?;
            let (spur, _) = euler::mev(
                body,
                keys.next(),
                Corner::Before(f0),
                start(0),
                c,
                [0.0, len],
            )?;
            vertices.push(spur.vertex);
            (Corner::Before(spur.fins[1]), None, vec![spur.edge])
        }
        Some(o) => {
            let (to, q) = match body.loops[o].vertex {
                Some(lone) => (Corner::Lone(o), body.vertices[lone].point),
                None => {
                    let f = body.loops[o].first_fin.ok_or_else(inconsistent)?;
                    (Corner::Before(f), body.vertices[body.start_of(f)].point)
                }
            };
            let line = Line::through(p0, q)?;
            let len = p0.distance(q);
            let c = body.add_curve(Curve::Line(line));
            let (mk, _) = euler::mekr(body, keys.next(), Corner::Before(f0), to, c, [0.0, len])?;
            let (sv, _) = euler::semv(body, keys.next(), mk.edge, len / 2.0, start(0))?;
            vertices.push(sv.vertex);
            let out = fin_with(body, sv.edge, Sense::Forward)?;
            let back = fin_with(body, mk.edge, Sense::Reversed)?;
            // The face's other loops stay with the side holding the loop's
            // first fin: the far side, past the spoke's outer part.
            euler::start_loop_at(body, out)?;
            (Corner::Before(out), Some(back), vec![mk.edge, sv.edge])
        }
    };
    for j in 0..edges.len() {
        let (s, ref curve, interval, map) = edges[j];
        let c = body.add_curve(curve.clone());
        if j + 1 < edges.len() {
            let (m, _) = euler::mev(body, keys.next(), at, start(j + 1), c, interval)?;
            vertices.push(m.vertex);
            made_rails.push((s, m.edge, map));
            at = Corner::Before(m.fins[1]);
        } else {
            let to = match (close_to, edges.len()) {
                (Some(back), _) => Corner::Before(back),
                (None, 1) => at,
                (None, _) => {
                    // Before the first path edge's fin out of the first
                    // vertex.
                    let first = made_rails[0].1;
                    let f = body
                        .edge_fins(first)
                        .find(|&f| body.start_of(f) == vertices[0])
                        .ok_or_else(inconsistent)?;
                    Corner::Before(f)
                }
            };
            let (m, _) = euler::mef(body, keys.next(), at, to, c, interval)?;
            made_rails.push((s, m.edge, map));
        }
    }
    for e in temporary {
        euler::kemr(body, e)?;
    }
    // The vertices at smooth joins, by the segments starting there.
    let mut corners = vec![None; chain.vertices.len()];
    for (j, &(s, _, _)) in made_rails.iter().enumerate() {
        // Path edge j starts at path vertex j: the start of its segment
        // along the chain, or its end against it.
        let seg = &plan.segments[s];
        let vi = if along {
            seg.edges[0]
        } else {
            let last = *seg.edges.last().expect("a segment has edges");
            (last + 1) % chain.edges.len()
        };
        if !matches!(plan.joints[vi], Joint::Closed) {
            corners[vi] = Some(vertices[j]);
        }
    }
    let mut rails: Vec<Option<RailEdge>> = vec![None; plan.segments.len()];
    for (s, e, map) in made_rails {
        rails[s] = Some((e, map));
    }
    // A ball that stands still has one vertex at both its joins, found by
    // the segment that starts there along the path.
    for (s, seg) in plan.segments.iter().enumerate() {
        if seg.ball {
            let (from, to) = (seg.edges[0], plan.segments[(s + 1) % k].edges[0]);
            let v = corners[from].or(corners[to]);
            (corners[from], corners[to]) = (v, v);
        }
    }
    Ok(Path { rails, corners })
}

/// Puts the rail face's cut beside a blended vertex on the end curve,
/// running from the rail face's crossing `pa`; `strip` is the face that
/// becomes the blend face.
fn end_curve(
    body: &mut Body,
    edge: EdgeId,
    pa: VertexId,
    strip: FaceId,
    curve: &EndCurve,
    work: &mut Work,
) -> Result<(), Error> {
    let along = body.edges[edge].start == pa;
    let (c, interval, map) = oriented(&curve.curve, curve.interval, along);
    let id = body.add_curve(c);
    euler::set_curve(body, edge, id, interval)?;
    work.tolerances.insert(edge, curve.tolerance);
    // The end curve's pcurves are on the blend surface, then the end
    // face's.
    let fins: Vec<FinId> = body.edge_fins(edge).collect();
    for f in fins {
        let k = usize::from(face_of(body, f) != strip);
        let (pc, m) = &curve.pcurves[k];
        work.pcurves.push((f, pc.clone(), compose(*m, map)));
    }
    Ok(())
}

/// Sets every pcurve the plan knows, finds the rest, and settles
/// tolerances.
fn finish(body: &mut Body, work: &Work, meter: &crate::work::Meter) -> Result<(), Error> {
    let mut tolerances = work.tolerances.clone();
    let set = |body: &mut Body, fin: FinId, pc: &Curve2, map: [f64; 2]| -> Result<(), Error> {
        let curve = body.add_curve2(pc.clone());
        euler::set_pcurve(body, fin, Some(Pcurve { curve, map }))?;
        Ok(())
    };
    for (fin, pc, map) in &work.pcurves {
        if body.fin(*fin).is_some() {
            set(body, *fin, pc, *map)?;
        }
    }
    for (edge, pc, map) in &work.rail_face {
        let fins: Vec<FinId> = body.edge_fins(*edge).collect();
        for f in fins {
            if !work.blend_faces.contains(&face_of(body, f)) {
                set(body, f, pc, *map)?;
            }
        }
    }
    for (edge, pc, map) in &work.blend_side {
        let fins: Vec<FinId> = body.edge_fins(*edge).collect();
        for f in fins {
            if work.blend_faces.contains(&face_of(body, f)) {
                set(body, f, pc, *map)?;
            }
        }
    }
    // Every other fin of a blend face: an exact pcurve where there is
    // one, else a fitted one, whose bound the edge's tolerance covers.
    for &face in &work.blend_faces {
        let fins: Vec<FinId> = body
            .face_loops(face)
            .flat_map(|l| body.loop_fins(l).collect::<Vec<_>>())
            .collect();
        for f in fins {
            if body.fins[f].pcurve.is_some() {
                continue;
            }
            let edge = body.fins[f].edge;
            let e = &body.edges[edge];
            let tol = tolerances.get(&edge).copied().unwrap_or(LINEAR_RESOLUTION);
            let surface = &body.surfaces[body.faces[face].surface];
            let curve = &body.curves[e.curve];
            let exact = match (surface, work.spines.get(&edge)) {
                // A rail on a pipe: its spine parameter and angle are known.
                (Surface::Pipe(_), Some(_)) => None,
                _ => crate::pcurve::exact(surface, curve, e.interval, tol),
            };
            let (pc, map, bound) = match exact {
                Some((c, m)) => (c, m, tol),
                None => {
                    let fitted = match (surface, work.spines.get(&edge)) {
                        (Surface::Pipe(pipe), Some(&[a, b])) => {
                            let uv = |t: f64| pipe_uv(pipe, a + b * t, curve.point(t));
                            // Aim at how far the rail is from the pipe: as
                            // far as the spine is from the offsets.
                            let [t0, t1] = e.interval;
                            let off = (0..=64)
                                .map(|i| {
                                    let t = t0 + (t1 - t0) * f64::from(i) / 64.0;
                                    let q = uv(t);
                                    surface.point(q.x, q.y).distance(curve.point(t))
                                })
                                .fold(tol, f64::max);
                            crate::intersect::fit_pcurve_by(
                                surface,
                                curve,
                                e.interval,
                                &uv,
                                4.0 * off,
                                meter,
                            )
                        }
                        _ => crate::intersect::fit_pcurve(surface, curve, e.interval, meter),
                    };
                    // An edge the blend made ending at a tolerant vertex
                    // (design 299: a section at a smooth join, whose
                    // segments' carriers are a tolerant edge's own curve
                    // and its faces' circle) lies as far off the face as
                    // the vertex's tube allows: fitted at that gap, as
                    // healing fits a tolerant edge, its tolerance covering
                    // it. Exact bodies' fits succeed at resolution.
                    let tube = [e.start, e.end]
                        .map(|v| body.vertices[v].tolerance.get())
                        .into_iter()
                        .fold(e.tolerance.get(), f64::max);
                    let fitted = match fitted {
                        Err(_) if tube > crate::tol::TOUCH_TOLERANCE => {
                            crate::intersect::fit_pcurve_tolerant(
                                surface, curve, e.interval, tol, meter,
                            )
                        }
                        f => f,
                    };
                    let (c, bound) = fitted.map_err(|_| Error::NoPcurve { edge, face })?;
                    (Curve2::Nurbs2(std::sync::Arc::new(c)), [0.0, 1.0], bound)
                }
            };
            set(body, f, &pc, map)?;
            let t = tolerances.entry(edge).or_insert(LINEAR_RESOLUTION);
            *t = t.max(bound);
        }
    }
    // An edge beside a concave one is carried on past its old end, and a
    // spline fitted to its old stretch ends there: past it the spline runs
    // off the edge (a pin's rim on a plate beside a hole's wall, 78 nm off
    // at a fillet of 0.1 mm, #2962). Where it no longer fits, it is fitted
    // again over the whole stretch. A curve that can't be stays, for
    // `check` to find.
    let outgrown: Vec<FinId> = body
        .fins()
        .filter(|&f| {
            let fin = &body.fins[f];
            let Some(pc) = fin.pcurve else { return false };
            let Curve2::Nurbs2(c) = &body.curves2[pc.curve] else {
                return false;
            };
            let e = &body.edges[fin.edge];
            let [d0, d1] = c.domain();
            let past = e.interval.iter().any(|t| {
                let s = pc.map[0] + pc.map[1] * t;
                s < d0 || s > d1
            });
            past && !crate::pcurve::fits(
                &body.surfaces[body.faces[face_of(body, f)].surface],
                &body.curves[e.curve],
                e.interval,
                tolerances
                    .get(&fin.edge)
                    .copied()
                    .unwrap_or(e.tolerance.get()),
                &(body.curves2[pc.curve].clone(), pc.map),
            )
        })
        .collect();
    for f in outgrown {
        let edge = body.fins[f].edge;
        let e = &body.edges[edge];
        let own = tolerances.get(&edge).copied().unwrap_or(e.tolerance.get());
        let surface = &body.surfaces[body.faces[face_of(body, f)].surface];
        let curve = &body.curves[e.curve];
        let (pc, map, bound) = match crate::pcurve::exact(surface, curve, e.interval, own) {
            Some((c, m)) => (c, m, own),
            None => match crate::intersect::fit_pcurve(surface, curve, e.interval, meter) {
                Ok((c, bound)) => (Curve2::Nurbs2(std::sync::Arc::new(c)), [0.0, 1.0], bound),
                Err(_) => continue,
            },
        };
        set(body, f, &pc, map)?;
        tolerances.insert(edge, own.max(bound));
    }
    // Edges: their own tolerance, and the gaps to their vertices.
    let mut edges: BTreeSet<EdgeId> = tolerances.keys().copied().collect();
    for &v in &work.vertices {
        if body.vertex(v).is_some() {
            edges.extend(body.vertex_edges(v));
        }
    }
    let gap = |body: &Body, edge: EdgeId| -> [f64; 2] {
        let e = &body.edges[edge];
        let c = &body.curves[e.curve];
        [
            c.point(e.interval[0])
                .distance(body.vertices[e.start].point),
            c.point(e.interval[1]).distance(body.vertices[e.end].point),
        ]
    };
    let grow = |x: f64| x * (1.0 + 1e-4) + 1e-12;
    for &edge in &edges {
        if body.edge(edge).is_none() {
            continue;
        }
        let [a, b] = gap(body, edge);
        let own = tolerances
            .get(&edge)
            .copied()
            .unwrap_or(body.edges[edge].tolerance.get());
        let t = own.max(grow(a)).max(grow(b)).max(LINEAR_RESOLUTION);
        euler::set_edge_tolerance(body, edge, Tolerance::new(t)?)?;
    }
    // Vertices: the gaps to their edges and their distance from their
    // faces.
    let mut vertices: BTreeSet<VertexId> = work.vertices.clone();
    for &edge in &edges {
        if let Some(e) = body.edge(edge) {
            vertices.insert(e.start);
            vertices.insert(e.end);
        }
    }
    for v in vertices {
        if body.vertex(v).is_none() {
            continue;
        }
        let p = body.vertices[v].point;
        let mut t = body.vertices[v].tolerance.get();
        for edge in body.vertex_edges(v) {
            let e = &body.edges[edge];
            let [a, b] = gap(body, edge);
            if e.start == v {
                t = t.max(grow(a));
            }
            if e.end == v {
                t = t.max(grow(b));
            }
            for f in body.edge_fins(edge) {
                let s = &body.surfaces[body.faces[face_of(body, f)].surface];
                t = t.max(grow(s.distance(p)));
            }
        }
        euler::set_vertex_tolerance(body, v, Tolerance::new(t.max(LINEAR_RESOLUTION))?)?;
    }
    Ok(())
}
