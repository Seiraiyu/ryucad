//! Chains of blended edges and the vertices between them.
//!
//! Every vertex of a blended edge is classed by how many edges meet there,
//! how many are blended, which meet tangentially (see [`super::convex`])
//! and how they are blended: a closed edge alone at its vertex; an end,
//! one blended edge cut off by the other faces there (one, or several in
//! a fan); two kinds of join, where two blended edges meet tangentially
//! and the blend runs on from one into the other; and the corners, where
//! blended edges meet at angles: a trim of two, a ball, a roll or a
//! mitre of three. Every other vertex is refused, naming it.
//!
//! Blended edges joined at joins make chains. The new rails of a chain
//! all go on one face, its rail face: at a smooth join it is the face the
//! two edges share, and the edge on the other side of every blended edge
//! becomes the rail there (see [`super::build`]).

use super::convex::{
    Bend, BendFail, bend, leaving, tangent_along, tangent_directions, tangent_within,
};
use super::spec::Spec;
use super::{BlendKind, Chamfer};
use crate::name::Name;
use crate::tol::TOUCH_TOLERANCE;
use crate::topo::{Body, EdgeId, FaceId, VertexId};
use crate::{BlendError, Error};
use std::collections::BTreeMap;

/// What happens at a vertex of a blended edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Class {
    /// A closed edge alone at its vertex.
    Closed,
    /// One blended edge and two others, all meeting at an angle: the
    /// blend runs on until `face`, the third face there, cuts it off.
    /// `cuts[i]` is the edge between the blended edge's `faces[i]` and
    /// `face`.
    End { face: FaceId, cuts: [EdgeId; 2] },
    /// One blended edge of a sheet and two laminar edges, one on each of
    /// its faces, lying in one plane: the blend runs on until that plane
    /// cuts it off at the sheet's boundary. `cuts[i]` is the laminar edge
    /// on the blended edge's `faces[i]`.
    Open { cuts: [EdgeId; 2] },
    /// Two blended edges meeting tangentially, and no other edge.
    Join,
    /// Two blended edges meeting tangentially, sharing the face `common`,
    /// and `smooth`, an edge between their other faces, which meet
    /// tangentially along it.
    SmoothJoin { smooth: EdgeId, common: FaceId },
    /// Three blended edges, fillets of one radius bending the same way,
    /// and no other edge: a ball corner (see [`super::corner`]).
    Corner,
    /// Two blended edges meeting at an angle, sharing a face, bending the
    /// same way, and a sharp edge between their other faces: each blend is
    /// trimmed by the other (see [`super::trim`]).
    Trim,
    /// Three blended edges, fillets, and no other edge, where one ball
    /// can't close them: `first`, the larger fillet or the only one
    /// bending its way, is built through the corner first, and the others
    /// roll over it (see [`super::stage`]).
    Rolled { first: EdgeId },
    /// Three blended edges, chamfers, and no other edge: mitred (see
    /// [`super::mitre`]).
    Mitre,
    /// One blended edge and three or more others: the blend runs on until
    /// every other face there cuts it off, in a chain of end curves (see
    /// [`fan`]).
    Fan,
}

/// The faces round `v` from one face of `edge` to the other, not
/// including them, and the edges between them, starting from the edge
/// between `from` and the first: the end faces of a blend of `edge`
/// ending at `v`, and the edges they meet along. `None` where the faces
/// don't go round the vertex once.
pub(crate) fn fan_from(
    body: &Body,
    edge: EdgeId,
    v: VertexId,
    from: FaceId,
) -> Option<(Vec<FaceId>, Vec<EdgeId>)> {
    let faces_of = |e: EdgeId| -> Vec<FaceId> {
        body.edge_fins(e)
            .map(|f| body.loops[body.fins[f].loop_].face)
            .collect()
    };
    let ends = faces_of(edge);
    let to = *ends.iter().find(|&&f| f != from)?;
    let around = body.vertex_edges(v);
    let (mut face, mut prev) = (from, edge);
    let (mut faces, mut edges) = (Vec::new(), Vec::new());
    for _ in 0..around.len() {
        let next = around
            .iter()
            .copied()
            .filter(|&g| g != prev && faces_of(g).contains(&face))
            .collect::<Vec<_>>();
        let [g] = next[..] else {
            return None;
        };
        edges.push(g);
        let f = faces_of(g);
        let [a, b] = f[..] else {
            return None;
        };
        face = if a == face { b } else { a };
        if face == to {
            return (edges.len() == around.len() - 1).then_some((faces, edges));
        }
        faces.push(face);
        prev = g;
    }
    None
}

/// The end faces round `v` of a blend of `edge`, from its first face.
fn fan(body: &Body, edge: EdgeId, v: VertexId) -> Option<(Vec<FaceId>, Vec<EdgeId>)> {
    let fin = body.edge_fins(edge).next()?;
    fan_from(body, edge, v, body.loops[body.fins[fin].loop_].face)
}

/// A maximal run of blended edges joined at joins.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Chain {
    /// Indices into the specs, in order along the chain, each with
    /// whether the edge runs along the chain.
    pub(crate) edges: Vec<(usize, bool)>,
    /// The vertex where each edge starts along the chain, and for an open
    /// chain the vertex after the last: one more than the edges, or as
    /// many for a closed chain.
    pub(crate) vertices: Vec<VertexId>,
    /// Each vertex's class.
    pub(crate) classes: Vec<Class>,
    pub(crate) closed: bool,
    /// The face each edge's new rail lies on, by its place along the
    /// chain. It may change at a smooth join (a switch, see
    /// [`Chain::switches`]): each segment's is the face the two edges
    /// share at the smooth join it starts at, or for an open chain's
    /// first at the one it ends at.
    pub(crate) rail_faces: Vec<FaceId>,
}

impl Chain {
    /// Which of the faces of the spec at place `p` along the chain is its
    /// rail face: 0 or 1. Callers pass the place they iterate by, so a
    /// long chain costs no search per edge (#1851).
    pub(crate) fn rail_side_at(&self, specs: &[Spec], p: usize) -> usize {
        let k = self.edges[p].0;
        usize::from(specs[k].faces[1] == self.rail_faces[p])
    }

    /// The chain railed on its edges' other faces, where it is free to:
    /// open, one face's edges only (no join between its edges but plain
    /// ones), and ending at ends. `None` otherwise.
    pub(crate) fn flipped(&self, specs: &[Spec]) -> Option<Chain> {
        let n = self.edges.len();
        let free = !self.closed
            && matches!(self.classes.first(), Some(Class::End { .. }))
            && matches!(self.classes.last(), Some(Class::End { .. }))
            && self.classes[1..n].iter().all(|c| matches!(c, Class::Join));
        if !free {
            return None;
        }
        let mut c = self.clone();
        for (p, &(k, _)) in self.edges.iter().enumerate() {
            c.rail_faces[p] = specs[k].faces[1 - self.rail_side_at(specs, p)];
        }
        Some(c)
    }

    /// The vertices (by place along the chain) where the rail face
    /// changes: smooth joins whose edge before (round a closed chain, the
    /// last edge before the first) rails on another face than the one the
    /// two edges share there. The edge after always rails on that shared
    /// face. A closed chain has none or at least two.
    pub(crate) fn switches(&self) -> Vec<usize> {
        let n = self.edges.len();
        let from = usize::from(!self.closed);
        (from..n)
            .filter(|&vi| self.rail_faces[(vi + n - 1) % n] != self.rail_faces[vi])
            .collect()
    }
}

/// The other edge at `v` that meets `edge` tangentially, when exactly one
/// does. Edges tangent within [`crate::tol::ANGULAR_RESOLUTION`] alone
/// come first; only where none is does the slack of [`leaving`] (the
/// ends' curvature times the resolution, a fit's error) decide. So the
/// slack settles a near miss and never makes a second edge go on: where
/// a box's edge runs straight on through a vertex, a boss's foot circle
/// leaving it 4e-11 rad off (inside its slack of 2e-6) is no fork (#477;
/// ryucad's `tests/paths.rs` pins it).
///
/// Past those, for a blend of size `size` (0 for none), an edge within
/// [`tangent_within`] of it runs on, when it is the only one.
pub(crate) fn next_tangent(body: &Body, edge: EdgeId, v: VertexId, size: f64) -> Option<EdgeId> {
    let (here, slack) = leaving(body, edge, v)?;
    let mut exact = Vec::new();
    let mut loose = Vec::new();
    let mut kinked = Vec::new();
    for g in body.vertex_edges(v) {
        if g == edge {
            continue;
        }
        let Some((d, s)) = leaving(body, g, v) else {
            continue;
        };
        if tangent_directions(here, d, 0.0) {
            exact.push(g);
        } else if tangent_directions(here, d, slack + s) {
            loose.push(g);
        } else if size > 0.0 && tangent_within(here, d, size) {
            kinked.push(g);
        }
    }
    match (exact.as_slice(), loose.as_slice(), kinked.as_slice()) {
        ([g], _, _) | ([], [g], _) | ([], [], [g]) => Some(*g),
        _ => None,
    }
}

/// A cut that runs on past its far end (#1786 item 2): where cut `cut`
/// of a blend ending at `v`, between the rail's face `rail` and the end
/// face `end`, ends at a vertex of three edges at which it runs on
/// tangentially (for a blend of size `size`) into `next`, an edge
/// between `rail` and another face `face`, and the third edge `smooth`,
/// between `end` and `face`, is smooth for the blend.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Run {
    /// The cut, and its far end.
    pub(crate) cut: EdgeId,
    pub(crate) vertex: VertexId,
    pub(crate) next: EdgeId,
    pub(crate) smooth: EdgeId,
    pub(crate) face: FaceId,
}

/// The run on from cut `cut` past its far end from `v`, if it has one
/// (see [`Run`]).
pub(crate) fn run_on(
    body: &Body,
    cut: EdgeId,
    v: VertexId,
    rail: FaceId,
    end: FaceId,
    size: f64,
) -> Option<Run> {
    let w = other_end(body, cut, v);
    if w == v {
        return None;
    }
    let around = body.vertex_edges(w);
    if around.len() != 3 {
        return None;
    }
    let faces_of = |e: EdgeId| -> Vec<FaceId> {
        body.edge_fins(e)
            .map(|f| body.loops[body.fins[f].loop_].face)
            .collect()
    };
    let next = next_tangent(body, cut, w, size)?;
    let smooth = *around.iter().find(|&&g| g != cut && g != next)?;
    let (nf, sf) = (faces_of(next), faces_of(smooth));
    let [a, b] = nf[..] else { return None };
    let face = if a == rail {
        b
    } else if b == rail {
        a
    } else {
        return None;
    };
    if face == end || !(sf.contains(&end) && sf.contains(&face)) || sf.len() != 2 {
        return None;
    }
    let smooth_for = match bend(body, smooth) {
        Ok(Bend::Smooth) => true,
        _ => size > 0.0 && tangent_along(body, smooth, TOUCH_TOLERANCE / size) == Some(true),
    };
    smooth_for.then_some(Run {
        cut,
        vertex: w,
        next,
        smooth,
        face,
    })
}

/// The far end of `edge` from `v`.
fn other_end(body: &Body, edge: EdgeId, v: VertexId) -> VertexId {
    let e = &body.edges[edge];
    if e.start == v { e.end } else { e.start }
}

/// The edges reachable from `edge` through vertices where an edge meets
/// exactly one other tangentially, in order along the chain: from one
/// end to the other for an open chain, from `edge` along its direction
/// for a closed one. Fails with `DeadEntity` for a dead edge.
pub(crate) fn tangent_chain(body: &Body, edge: EdgeId) -> Result<Vec<EdgeId>, Error> {
    tangent_chain_within(body, edge, 0.0)
}

/// As [`tangent_chain`], for a blend of size `size`: edges kinked within
/// [`tangent_within`] for it run on too, as [`chains`] joins them.
pub(crate) fn tangent_chain_within(
    body: &Body,
    edge: EdgeId,
    size: f64,
) -> Result<Vec<EdgeId>, Error> {
    let e = crate::euler::live(&body.edges, edge)?;
    let (start, end) = (e.start, e.end);
    let limit = body.edges().count();
    let walk = |from: VertexId| -> (Vec<EdgeId>, bool) {
        let (mut out, mut cur, mut v) = (Vec::new(), edge, from);
        while out.len() < limit {
            match next_tangent(body, cur, v, size) {
                Some(g) if g == edge => return (out, true),
                Some(g) => {
                    out.push(g);
                    v = other_end(body, g, v);
                    cur = g;
                }
                None => break,
            }
        }
        (out, false)
    };
    let (ahead, closed) = walk(end);
    if closed {
        return Ok(core::iter::once(edge).chain(ahead).collect());
    }
    let (behind, _) = if start == end {
        (Vec::new(), false)
    } else {
        walk(start)
    };
    Ok(behind
        .into_iter()
        .rev()
        .chain([edge])
        .chain(ahead)
        .collect())
}

/// The chains of the resolved edges, each vertex classed, in order of
/// their first edge's name. Fails at the first vertex, by name, that
/// can't be built: an edge whose bend can't be given, a blended edge
/// meeting an unblended one tangentially, tangent edges blended
/// differently, or a vertex of any other kind.
pub(crate) fn chains(body: &Body, specs: &[Spec]) -> Result<Vec<Chain>, Error> {
    let index: BTreeMap<EdgeId, usize> =
        specs.iter().enumerate().map(|(k, s)| (s.edge, k)).collect();
    let mut vertices: Vec<VertexId> = specs
        .iter()
        .flat_map(|s| {
            let e = &body.edges[s.edge];
            [e.start, e.end]
        })
        .collect();
    vertices.sort_by_key(|&v| body.vertices[v].name);
    vertices.dedup();
    let mut classes: BTreeMap<VertexId, Class> = BTreeMap::new();
    for &v in &vertices {
        classes.insert(v, classify(body, specs, &index, v)?);
    }
    let mut seen = vec![false; specs.len()];
    let mut out = Vec::new();
    for k in 0..specs.len() {
        if !seen[k] {
            let chain = walk(body, specs, &index, &classes, k)?;
            for &(j, _) in &chain.edges {
                seen[j] = true;
            }
            out.push(chain);
        }
    }
    Ok(out)
}

/// The class of vertex `v`.
fn classify(
    body: &Body,
    specs: &[Spec],
    index: &BTreeMap<EdgeId, usize>,
    v: VertexId,
) -> Result<Class, Error> {
    let at = body.vertices[v].name;
    let unsupported = || -> Error { BlendError::Unsupported { at }.into() };
    let edges = body.vertex_edges(v);
    let blended: Vec<EdgeId> = edges
        .iter()
        .copied()
        .filter(|e| index.contains_key(e))
        .collect();
    let closed = |e: EdgeId| body.edges[e].start == body.edges[e].end;
    if edges.len() == 1 {
        return if closed(edges[0]) {
            Ok(Class::Closed)
        } else {
            Err(unsupported())
        };
    }
    if edges.iter().any(|&e| closed(e)) {
        return Err(unsupported());
    }
    let dirs: Vec<_> = edges.iter().map(|&e| leaving(body, e, v)).collect();
    let tangent = |i: usize, j: usize| match (dirs[i], dirs[j]) {
        (Some(a), Some(b)) => tangent_directions(a.0, b.0, a.1 + b.1),
        _ => false,
    };
    // Past the size-free rule, edges kinked within what a blend of `size`
    // spans meet tangentially for it (see [`tangent_within`]).
    let tangent_for = |i: usize, j: usize, size: f64| {
        tangent(i, j)
            || match (dirs[i], dirs[j]) {
                (Some(a), Some(b)) => tangent_within(a.0, b.0, size),
                _ => false,
            }
    };
    let size_of = |e: EdgeId| specs[index[&e]].kind.reach();
    let pos = |e: EdgeId| edges.iter().position(|&x| x == e).expect("at v");
    for &e in &blended {
        for (j, &g) in edges.iter().enumerate() {
            if !index.contains_key(&g) && tangent_for(pos(e), j, size_of(e)) {
                return Err(BlendError::OpenTangentChain {
                    blended: body.edges[e].name,
                    open: body.edges[g].name,
                }
                .into());
            }
        }
    }
    let face_set = |e: EdgeId| specs[index[&e]].faces;
    // A sheet's boundary: laminar edges have one face.
    let laminar: Vec<EdgeId> = edges
        .iter()
        .copied()
        .filter(|&e| body.edge_fins(e).nth(1).is_none())
        .collect();
    if !laminar.is_empty() {
        return open_class(body, specs, index, &blended, &edges, &laminar, at);
    }
    let faces_of = |e: EdgeId| -> [FaceId; 2] {
        let fins: Vec<_> = body.edge_fins(e).collect();
        [0, 1].map(|k| body.loops[body.fins[fins[k]].loop_].face)
    };
    match (blended.len(), edges.len()) {
        (1, 3) => {
            let e = blended[0];
            let faces = face_set(e);
            let others: Vec<EdgeId> = edges.iter().copied().filter(|&g| g != e).collect();
            let [x, y] = [others[0], others[1]].map(faces_of);
            // The third face is the one the other two edges share.
            let third = x
                .iter()
                .copied()
                .find(|f| y.contains(f) && !faces.contains(f));
            let Some(third) = third else {
                return Err(unsupported());
            };
            let mut cuts = [others[0]; 2];
            for (i, &f) in faces.iter().enumerate() {
                let cut = others
                    .iter()
                    .copied()
                    .find(|&g| faces_of(g).contains(&f) && faces_of(g).contains(&third));
                cuts[i] = cut.ok_or_else(unsupported)?;
            }
            if cuts[0] == cuts[1] {
                return Err(unsupported());
            }
            Ok(Class::End { face: third, cuts })
        }
        (2, n @ (2 | 3))
            if tangent_for(
                pos(blended[0]),
                pos(blended[1]),
                size_of(blended[0]).max(size_of(blended[1])),
            ) =>
        {
            let (a, b) = (blended[0], blended[1]);
            let size = size_of(a).max(size_of(b));
            same_size(body, specs, index[&a], index[&b])?;
            if n == 2 {
                return Ok(Class::Join);
            }
            let (fa, fb) = (face_set(a), face_set(b));
            let common: Vec<FaceId> = fa.iter().copied().filter(|f| fb.contains(f)).collect();
            let [common] = common[..] else {
                return Err(unsupported());
            };
            let smooth = edges
                .iter()
                .copied()
                .find(|&g| g != a && g != b)
                .expect("a third edge");
            let sides = faces_of(smooth);
            let others = [fa, fb].map(|f| f[usize::from(f[0] == common)]);
            let between = sides.contains(&others[0]) && sides.contains(&others[1]);
            // `bend` judges smoothness before it certifies a sign, so an
            // uncertain third edge is not smooth: the faces it bends
            // between may turn tangent at its ends (a spline fitted to a
            // fillet, creased by 1.2e-4 rad: NIST FTC 07's edge #1869,
            // #378), but a smooth join needs it smooth all along, so the
            // vertex is one no blend here builds, whichever way it bends.
            // Past that, faces kinked along it within what the blend spans
            // are smooth for it, as its edges are at the vertex.
            match bend(body, smooth) {
                Ok(Bend::Smooth) if between => Ok(Class::SmoothJoin { smooth, common }),
                _ if between
                    && tangent_along(body, smooth, TOUCH_TOLERANCE / size) == Some(true) =>
                {
                    Ok(Class::SmoothJoin { smooth, common })
                }
                _ => Err(unsupported()),
            }
        }
        (1, n) if n > 3 => {
            // The blend runs on past the vertex and is cut off by every
            // other face there, one after another.
            fan(body, blended[0], v).ok_or_else(unsupported)?;
            Ok(Class::Fan)
        }
        (2, 3) => {
            // Two blended edges meeting at an angle and a sharp one: the
            // blends trim each other, if they share a face and the sharp
            // edge lies between their other faces.
            let (fa, fb) = (face_set(blended[0]), face_set(blended[1]));
            let shared = fa.iter().filter(|f| fb.contains(f)).count();
            let sharp = edges
                .iter()
                .copied()
                .find(|g| !blended.contains(g))
                .expect("a third edge");
            let others = [fa, fb].map(|f| {
                f.iter()
                    .copied()
                    .find(|x| !fa.contains(x) || !fb.contains(x))
            });
            let between = others
                .iter()
                .all(|o| o.is_some_and(|o| faces_of(sharp).contains(&o)));
            if !(shared == 1 && between) {
                return Err(unsupported());
            }
            // Bending opposite ways, the blends lie either side of the
            // shared face and never meet.
            let bends = [blended[0], blended[1]].map(|e| bend(body, e));
            match bends {
                [Ok(a), Ok(b)] if a == b && a != Bend::Smooth => Ok(Class::Trim),
                [Err(BendFail::Uncertain), _] | [_, Err(BendFail::Uncertain)] => {
                    Err(BlendError::Uncertain { at }.into())
                }
                _ => Err(unsupported()),
            }
        }
        (3, 3) => corner_class(body, specs, &blended, at),
        _ => Err(unsupported()),
    }
}

/// The class of a vertex on a sheet's boundary: one blended edge and a
/// laminar edge on each of its faces, nothing else, is an open end;
/// anything else is refused, naming the vertex.
fn open_class(
    body: &Body,
    specs: &[Spec],
    index: &BTreeMap<EdgeId, usize>,
    blended: &[EdgeId],
    edges: &[EdgeId],
    laminar: &[EdgeId],
    at: Name,
) -> Result<Class, Error> {
    let unsupported = || -> Error { BlendError::Unsupported { at }.into() };
    let ([e], 3, 2) = (blended, edges.len(), laminar.len()) else {
        return Err(unsupported());
    };
    let faces = specs[index[e]].faces;
    let face_of = |l: EdgeId| -> Option<FaceId> {
        let f = body.edge_fins(l).next()?;
        Some(body.loops[body.fins[f].loop_].face)
    };
    let mut cuts = [laminar[0]; 2];
    for (i, &f) in faces.iter().enumerate() {
        let on: Vec<EdgeId> = laminar
            .iter()
            .copied()
            .filter(|&l| face_of(l) == Some(f))
            .collect();
        let [l] = on[..] else {
            return Err(unsupported());
        };
        cuts[i] = l;
    }
    Ok(Class::Open { cuts })
}

/// The class of a vertex where three blended edges meet at angles: a
/// ball corner when they are fillets of one radius that bend the same
/// way; rolled, built in two stages, when one of them is a larger fillet
/// than the other two, or the only one bending its way, and the other two
/// are fillets of one radius; mitred when all three are chamfers.
/// Anything else is refused.
fn corner_class(body: &Body, specs: &[Spec], blended: &[EdgeId], at: Name) -> Result<Class, Error> {
    let unsupported = || -> Error { BlendError::Unsupported { at }.into() };
    let mut radii = Vec::with_capacity(3);
    let mut convex = Vec::with_capacity(3);
    let chamfers = blended
        .iter()
        .filter(|&&e| {
            let s = specs.iter().find(|s| s.edge == e).expect("a blended edge");
            matches!(s.kind, BlendKind::Chamfer(_))
        })
        .count();
    match chamfers {
        0 => {}
        3 => return Ok(Class::Mitre),
        _ => return Err(unsupported()),
    }
    for &e in blended {
        let s = specs.iter().find(|s| s.edge == e).expect("a blended edge");
        let BlendKind::Fillet { radius } = s.kind else {
            return Err(unsupported());
        };
        radii.push(radius);
        convex.push(match bend(body, e) {
            Ok(Bend::Convex) => true,
            Ok(Bend::Concave) => false,
            Ok(Bend::Smooth) => return Err(BlendError::SmoothEdge { edge: s.name }.into()),
            Err(BendFail::Changes) => {
                return Err(BlendError::ConvexityChanges { edge: s.name }.into());
            }
            Err(BendFail::Uncertain) => return Err(BlendError::Uncertain { at }.into()),
        });
    }
    // The edge unlike the other two, which are alike, if there is one.
    let odd = |same: &dyn Fn(usize, usize) -> bool| -> Option<usize> {
        (0..3).find(|&i| {
            let (j, k) = ((i + 1) % 3, (i + 2) % 3);
            same(j, k) && !same(i, j)
        })
    };
    let rest_alike = |i: usize| radii[(i + 1) % 3] == radii[(i + 2) % 3];
    match odd(&|i, j| convex[i] == convex[j]) {
        Some(i) if rest_alike(i) => Ok(Class::Rolled { first: blended[i] }),
        Some(_) => Err(unsupported()),
        None => match odd(&|i, j| radii[i] == radii[j]) {
            None if radii[0] == radii[1] => Ok(Class::Corner),
            Some(i) if radii[i] > radii[(i + 1) % 3] => Ok(Class::Rolled { first: blended[i] }),
            _ => Err(unsupported()),
        },
    }
}

/// How an edge is blended, seen from a face it shares with a tangent
/// neighbour: a chamfer's setbacks on that face and on the other.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Sizes {
    Fillet(f64),
    Setbacks([f64; 2]),
    Angle {
        distance: f64,
        angle: f64,
        on_shared: bool,
    },
}

fn sizes(body: &Body, s: &Spec, shared: Option<FaceId>) -> Sizes {
    let on_shared = |face: Name| Some(face) == shared.map(|f| body.faces[f].name);
    match s.kind {
        BlendKind::Fillet { radius } => Sizes::Fillet(radius),
        BlendKind::Chamfer(Chamfer::Equal { distance }) => Sizes::Setbacks([distance; 2]),
        BlendKind::Chamfer(Chamfer::Distances {
            first,
            second,
            first_face,
        }) => Sizes::Setbacks(if on_shared(first_face) {
            [first, second]
        } else {
            [second, first]
        }),
        BlendKind::Chamfer(Chamfer::DistanceAngle {
            distance,
            angle,
            face,
        }) => Sizes::Angle {
            distance,
            angle,
            on_shared: on_shared(face),
        },
    }
}

/// Fails with `SizeChangeAlongChain` unless specs `a` and `b`, which meet
/// tangentially, blend the same way: the same fillet radius, or the same
/// chamfer on the face they share and on their other faces.
fn same_size(body: &Body, specs: &[Spec], a: usize, b: usize) -> Result<(), Error> {
    let (x, y) = (&specs[a], &specs[b]);
    let shared = x.faces.iter().copied().find(|f| y.faces.contains(f));
    if sizes(body, x, shared) == sizes(body, y, shared) {
        return Ok(());
    }
    let mut names = [x.name, y.name];
    names.sort();
    Err(BlendError::SizeChangeAlongChain {
        a: names[0],
        b: names[1],
    }
    .into())
}

/// The chain holding spec `k`.
fn walk(
    body: &Body,
    specs: &[Spec],
    index: &BTreeMap<EdgeId, usize>,
    classes: &BTreeMap<VertexId, Class>,
    k: usize,
) -> Result<Chain, Error> {
    let e = &body.edges[specs[k].edge];
    if e.start == e.end {
        let rail_face = choose_rail_face(body, specs, &[k]);
        return Ok(Chain {
            edges: vec![(k, true)],
            vertices: vec![e.start],
            classes: vec![Class::Closed],
            closed: true,
            rail_faces: vec![rail_face],
        });
    }
    // The next blended edge on past `v` from spec `j`, at a join.
    let next = |j: usize, v: VertexId| -> Option<usize> {
        match classes[&v] {
            Class::Join | Class::SmoothJoin { .. } => {
                let other = body
                    .vertex_edges(v)
                    .into_iter()
                    .find(|g| *g != specs[j].edge && index.contains_key(g))?;
                Some(index[&other])
            }
            _ => None,
        }
    };
    let mut edges = vec![(k, true)];
    let mut vertices = vec![e.start, e.end];
    let mut closed = false;
    // Ahead, from the edge's end.
    let (mut j, mut v) = (k, e.end);
    while let Some(n) = next(j, v) {
        if n == k {
            closed = true;
            vertices.pop();
            break;
        }
        let forward = body.edges[specs[n].edge].start == v;
        v = other_end(body, specs[n].edge, v);
        edges.push((n, forward));
        vertices.push(v);
        j = n;
    }
    if !closed {
        // Behind, from the edge's start.
        let (mut j, mut v) = (k, e.start);
        while let Some(n) = next(j, v) {
            let forward = body.edges[specs[n].edge].end == v;
            v = other_end(body, specs[n].edge, v);
            edges.insert(0, (n, forward));
            vertices.insert(0, v);
            j = n;
        }
    }
    let chain_classes: Vec<Class> = vertices.iter().map(|v| classes[v]).collect();
    let members: Vec<usize> = edges.iter().map(|&(j, _)| j).collect();
    let commons: Vec<Option<FaceId>> = chain_classes
        .iter()
        .map(|c| match c {
            Class::SmoothJoin { common, .. } => Some(*common),
            _ => None,
        })
        .collect();
    // Each edge rails on the face shared at the smooth join its segment
    // starts at: for a closed chain the last one before it round the
    // chain, for an open one the last before it or, in the first
    // segment, the first after it.
    let last = commons.iter().rev().find_map(|&c| c);
    let first = commons.iter().find_map(|&c| c);
    let mut current = match (closed, last, first) {
        (true, Some(f), _) | (false, _, Some(f)) => f,
        _ => choose_rail_face(body, specs, &members),
    };
    let mut rail_faces = Vec::with_capacity(edges.len());
    for c in commons.iter().take(edges.len()) {
        if let Some(c) = *c {
            current = c;
        }
        rail_faces.push(current);
    }
    Ok(Chain {
        edges,
        vertices,
        classes: chain_classes,
        closed,
        rail_faces,
    })
}

/// The rail face of a chain with no smooth join, whose edges all have the
/// same two faces: the one with the lower name.
fn choose_rail_face(body: &Body, specs: &[Spec], members: &[usize]) -> FaceId {
    let faces = specs[members[0]].faces;
    if body.faces[faces[0]].name < body.faces[faces[1]].name {
        faces[0]
    } else {
        faces[1]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blend::EdgeBlend;
    use crate::blend::spec::resolve;
    use crate::blend::tests::{block, edge_of, slot};
    use crate::name::FaceRole;
    use crate::topo::EntityId;

    fn fillet(edge: Name, radius: f64) -> EdgeBlend {
        EdgeBlend {
            edge,
            kind: BlendKind::Fillet { radius },
        }
    }

    fn chains_of(b: &Body, blends: &[EdgeBlend]) -> Result<Vec<Chain>, Error> {
        let specs = resolve(b, blends)?;
        chains(b, &specs)
    }

    /// The cap edges of a slot at `z`, in name order.
    fn cap_edges(b: &Body, z: f64) -> Vec<Name> {
        let mut out: Vec<Name> = b
            .edges()
            .filter(|&e| {
                let ed = b.edge(e).unwrap();
                let p = b.vertex(ed.start).unwrap().point;
                let q = b.vertex(ed.end).unwrap().point;
                (p.z - z).abs() < 1e-9 && (q.z - z).abs() < 1e-9
            })
            .map(|e| b.edge(e).unwrap().name)
            .collect();
        out.sort();
        out
    }

    #[test]
    fn one_box_edge_ends_at_both_vertices() {
        let b = block();
        let e = edge_of(&b, FaceRole::PlusX, FaceRole::PlusZ);
        let c = chains_of(&b, &[fillet(e, 0.1)]).unwrap();
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].edges, [(0, true)]);
        assert!(!c[0].closed);
        assert_eq!(c[0].vertices.len(), 2);
        for class in &c[0].classes {
            let Class::End { face, cuts } = class else {
                panic!("{class:?}")
            };
            let name = b.face(*face).unwrap().name;
            assert!(
                name == crate::blend::tests::face_name(FaceRole::PlusY)
                    || name == crate::blend::tests::face_name(FaceRole::MinusY)
            );
            assert_ne!(cuts[0], cuts[1]);
        }
    }

    #[test]
    fn two_box_edges_at_a_corner_trim_each_other() {
        let b = block();
        let e = edge_of(&b, FaceRole::PlusX, FaceRole::PlusZ);
        let g = edge_of(&b, FaceRole::PlusY, FaceRole::PlusZ);
        let c = chains_of(&b, &[fillet(e, 0.1), fillet(g, 0.1)]).unwrap();
        assert_eq!(c.len(), 2);
        for chain in &c {
            assert_eq!(
                chain.classes.iter().filter(|x| **x == Class::Trim).count(),
                1
            );
        }
    }

    #[test]
    fn three_box_edges_meet_in_a_ball_or_roll() {
        let b = block();
        let [e, g, h] = [
            edge_of(&b, FaceRole::PlusX, FaceRole::PlusZ),
            edge_of(&b, FaceRole::PlusY, FaceRole::PlusZ),
            edge_of(&b, FaceRole::PlusX, FaceRole::PlusY),
        ];
        let c = chains_of(&b, &[fillet(e, 0.1), fillet(g, 0.1), fillet(h, 0.1)]).unwrap();
        assert_eq!(c.len(), 3);
        assert!(c.iter().all(|x| x.classes.contains(&Class::Corner)));
        // One larger is rolled over by the others; three sizes are
        // refused.
        let c = chains_of(&b, &[fillet(e, 0.1), fillet(g, 0.1), fillet(h, 0.2)]).unwrap();
        let he = crate::blend::tests::edge_id(&b, h);
        assert!(
            c.iter()
                .all(|x| x.classes.contains(&Class::Rolled { first: he }))
        );
        let err = chains_of(&b, &[fillet(e, 0.1), fillet(g, 0.2), fillet(h, 0.3)]).unwrap_err();
        assert!(matches!(
            err,
            Error::InvalidBlend(BlendError::Unsupported { .. })
        ));
    }

    #[test]
    fn a_rim_is_closed() {
        let (b, _) = crate::primitive::cylinder(
            crate::name::OpKey(1),
            1.0,
            1.0,
            &crate::geom::Rigid::IDENTITY,
        )
        .unwrap();
        let e = b.edges().next().unwrap();
        let c = chains_of(&b, &[fillet(b.edge(e).unwrap().name, 0.1)]).unwrap();
        assert_eq!(c[0].classes, [Class::Closed]);
        assert!(c[0].closed);
    }

    /// A chain's rail side read by its place along the chain (#1851): at
    /// every place of the slot's cap, the side whose face is the rail
    /// face there.
    #[test]
    fn rail_sides_are_read_by_place() {
        let b = slot();
        let caps = cap_edges(&b, 1.0);
        let blends: Vec<EdgeBlend> = caps.iter().map(|&n| fillet(n, 0.1)).collect();
        let specs = resolve(&b, &blends).unwrap();
        let c = chains(&b, &specs).unwrap();
        for (p, &(k, _)) in c[0].edges.iter().enumerate() {
            let side = c[0].rail_side_at(&specs, p);
            assert_eq!(specs[k].faces[side], c[0].rail_faces[p]);
        }
    }

    #[test]
    fn a_slots_cap_is_a_closed_chain_of_smooth_joins() {
        let b = slot();
        let caps = cap_edges(&b, 1.0);
        assert_eq!(caps.len(), 4);
        let blends: Vec<EdgeBlend> = caps.iter().map(|&n| fillet(n, 0.1)).collect();
        let c = chains_of(&b, &blends).unwrap();
        assert_eq!(c.len(), 1);
        assert!(c[0].closed);
        assert_eq!(c[0].edges.len(), 4);
        assert_eq!(c[0].vertices.len(), 4);
        let top = c[0].rail_faces[0];
        for class in &c[0].classes {
            assert!(matches!(class, Class::SmoothJoin { common, .. } if *common == top));
        }
        // Consecutive edges share the vertex between them.
        let specs = resolve(&b, &blends).unwrap();
        for (i, &(k, fwd)) in c[0].edges.iter().enumerate() {
            let e = b.edge(specs[k].edge).unwrap();
            let (s, t) = if fwd {
                (e.start, e.end)
            } else {
                (e.end, e.start)
            };
            assert_eq!(s, c[0].vertices[i]);
            assert_eq!(t, c[0].vertices[(i + 1) % 4]);
        }
        // One of them alone is open at both ends.
        let err = chains_of(&b, &blends[..1]).unwrap_err();
        assert!(matches!(
            err,
            Error::InvalidBlend(BlendError::OpenTangentChain { .. })
        ));
        // Different sizes along the chain.
        let mut mixed = blends.clone();
        mixed[0].kind = BlendKind::Fillet { radius: 0.2 };
        let err = chains_of(&b, &mixed).unwrap_err();
        assert!(matches!(
            err,
            Error::InvalidBlend(BlendError::SizeChangeAlongChain { .. })
        ));
    }

    #[test]
    fn an_edge_split_in_two_joins() {
        let mut b = block();
        let n = edge_of(&b, FaceRole::PlusX, FaceRole::PlusZ);
        let Some(EntityId::Edge(e)) = b.by_name(n) else {
            panic!()
        };
        let (t0, t1) = (
            b.edge(e).unwrap().interval[0],
            b.edge(e).unwrap().interval[1],
        );
        let p = b
            .curve(b.edge(e).unwrap().curve)
            .unwrap()
            .point((t0 + t1) / 2.0);
        let (s, _) =
            crate::euler::semv(&mut b, crate::name::OpKey(5), e, (t0 + t1) / 2.0, p).unwrap();
        crate::pcurve::fill(&mut b).unwrap();
        let halves = [b.edge(e).unwrap().name, b.edge(s.edge).unwrap().name];
        let c = chains_of(&b, &[fillet(halves[0], 0.1), fillet(halves[1], 0.1)]).unwrap();
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].edges.len(), 2);
        assert!(matches!(
            c[0].classes[..],
            [Class::End { .. }, Class::Join, Class::End { .. }]
        ));
        let err = chains_of(&b, &[fillet(halves[0], 0.1)]).unwrap_err();
        assert!(matches!(
            err,
            Error::InvalidBlend(BlendError::OpenTangentChain { .. })
        ));
    }

    #[test]
    fn tangent_chains_follow_the_slot() {
        let b = slot();
        let caps = cap_edges(&b, 0.0);
        let Some(EntityId::Edge(e)) = b.by_name(caps[0]) else {
            panic!()
        };
        let chain = tangent_chain(&b, e).unwrap();
        assert_eq!(chain.len(), 4);
        assert_eq!(chain[0], e);
        let mut names: Vec<Name> = chain.iter().map(|&x| b.edge(x).unwrap().name).collect();
        names.sort();
        assert_eq!(names, caps);
        // A box edge is a chain of one.
        let bx = block();
        let n = edge_of(&bx, FaceRole::PlusX, FaceRole::PlusZ);
        let Some(EntityId::Edge(g)) = bx.by_name(n) else {
            panic!()
        };
        assert_eq!(tangent_chain(&bx, g).unwrap(), [g]);
    }

    #[test]
    fn a_circle_nearly_tangent_where_an_edge_runs_on_is_no_fork() {
        // A boss on a box's top whose foot circle touches its front edge
        // at (10, 0, 5) mm: the circle leaves that vertex a few 1e-11 rad
        // from the edge, inside its curvature's slack, while the edge's
        // other half runs exactly on. The chain goes through (#477).
        use crate::boolean::{BooleanOp, Tool, ToolKey, boolean};
        use crate::geom::{Rigid, Vector3};
        use crate::name::OpKey;
        let mm = 1e-3;
        let b = crate::primitive::block(OpKey(1), 20.0 * mm, 10.0 * mm, 5.0 * mm, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let boss = crate::primitive::cylinder(OpKey(2), 5.0 * mm, 3.0 * mm, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let place = Rigid::translation(Vector3::new(10.0 * mm, 5.0 * mm, 5.0 * mm));
        let tools = [Tool {
            key: ToolKey(1),
            body: &boss,
            place,
        }];
        let u = boolean(OpKey(3), BooleanOp::Unite, &b, &tools).unwrap().0;
        let front: Vec<EdgeId> = u
            .edges()
            .filter(|&e| {
                let ed = u.edge(e).unwrap();
                let p = u.vertex(ed.start).unwrap().point;
                let q = u.vertex(ed.end).unwrap().point;
                [p, q]
                    .iter()
                    .all(|x| x.y.abs() < 1e-9 && (x.z - 5.0 * mm).abs() < 1e-9)
            })
            .collect();
        assert_eq!(front.len(), 2, "the front edge in two halves");
        let mut chain = tangent_chain(&u, front[0]).unwrap();
        chain.sort();
        assert_eq!(chain, front);
    }
}
