//! Blends: fillets and chamfers on the edges of solid bodies (design 43).
//!
//! A blend takes any set of edges, each with its own fillet radius or
//! chamfer, and rounds or bevels each where it is convex and fills it
//! where it is concave. The pipeline makes every decision before it
//! changes anything: the edges are resolved and checked ([`spec`]), which
//! way each bends is certified ([`convex`]), they are grouped into chains
//! joined tangentially and every vertex is classed ([`chain`]); each
//! chain's geometry is made in parallel ([`plan`]): for fillets, spines
//! from the faces' offsets ([`spine`]), rails ([`rail`]) and the surfaces
//! the balls sweep ([`fillet`]); for chamfers, rails set back along the
//! faces and the planes, cones or ruled surfaces between them
//! ([`chamfer`]); and where the blends end ([`end`]), meet in a ball
//! ([`corner`]), trim each other ([`trim`]) or are mitred ([`mitre`]).
//! Every new curve is checked to stay on its face ([`overflow`]). Only
//! then is a copy of the body rebuilt through Euler operators ([`build`])
//! and its new entities named from the blend's key and the names around
//! them ([`names`]). Where one ball can't close a corner, the blend is
//! built in stages, the smaller blends rolling over the larger
//! ([`stage`]).
//!
//! Only faces on the analytic surfaces (planes, cylinders, cones, spheres
//! and tori) and on earlier fillets' pipes may be blended; the rest is
//! refused with [`BlendError::Unsupported`], never guessed.

mod build;
mod chain;
mod chamfer;
pub(crate) mod convex;
mod corner;
mod end;
mod fillet;
mod mitre;
mod names;
mod overflow;
mod plan;
mod rail;
mod spec;
pub(crate) mod spine;
mod stage;
mod still;
mod trim;

use crate::name::Derive;
use crate::name::{BlendRole, Journal, Name, OpKey, Role};
use crate::topo::{Body, EdgeId, EntityId};
use crate::work::{Meter, Work};
use crate::{BlendError, Error, TopologyError};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

/// Where two surfaces meet. A pipe on an analytic anchor (an earlier
/// fillet's) against an analytic surface by the pipe's own tracer, as
/// blends always have; anything else (two pipes, a pipe against a spline,
/// a swept surface or an offset, any pair with no pipe on an analytic
/// anchor) by [`crate::intersect::surface_surface`], under the trace cap:
/// the general tracer certifies their tangent crossings at ball corners
/// and trims (#177, plan 15.D).
fn meet(
    a: &crate::geom::Surface,
    b: &crate::geom::Surface,
    region: &crate::geom::Box3,
    meter: &Meter,
) -> Result<crate::intersect::SurfaceHit, crate::intersect::Failure> {
    use crate::geom::Surface;
    use crate::intersect::implicit::Implicit;
    let footed = |s: &Surface| matches!(s, Surface::Pipe(p) if p.rail().is_none());
    let analytic = |s: &Surface| Implicit::of(s).is_some();
    if (footed(a) && analytic(b)) || (footed(b) && analytic(a)) {
        return crate::intersect::pipe_surface_in(a, b, region, meter);
    }
    // The general tracer may certify a tangent crossing from one surface
    // and not from the other: two fillets' cylinders at a trim, each
    // touching the shared face where the rails cross, certify in one
    // order only. Which blend comes first is a tie of slot order (#1711),
    // so the other order is tried where the first is uncertain, and its
    // pcurves put back in the order given. Either answer is certified.
    match crate::intersect::surface_surface_in(a, b, region, meter) {
        Err(crate::intersect::Failure::Uncertain) => {
            let mut hit = crate::intersect::surface_surface_in(b, a, region, meter)?;
            if let crate::intersect::SurfaceHit::Meet { branches, .. } = &mut hit {
                for br in branches {
                    br.pcurves.swap(0, 1);
                }
            }
            Ok(hit)
        }
        other => other,
    }
}

/// What a blend does to one edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BlendKind {
    /// A rolling-ball fillet of this radius.
    Fillet { radius: f64 },
    /// A bevel set back from the edge along each face.
    Chamfer(Chamfer),
}

impl BlendKind {
    /// How far the blend reaches from its edge: a fillet's radius, a
    /// chamfer's larger setback. Edges kinked at a vertex by up to
    /// `TOUCH_TOLERANCE` over this are tangent for the blend (ryukei 32.B).
    pub fn reach(&self) -> f64 {
        match *self {
            BlendKind::Fillet { radius } => radius,
            BlendKind::Chamfer(Chamfer::Equal { distance }) => distance,
            BlendKind::Chamfer(Chamfer::Distances { first, second, .. }) => first.max(second),
            BlendKind::Chamfer(Chamfer::DistanceAngle {
                distance, angle, ..
            }) => distance.max(distance * crate::math::tan(angle)),
        }
    }
}

/// How far a chamfer is set back from its edge on each face: a sphere of
/// that radius swept along the edge meets the face there, so on a planar
/// face it is the distance from the edge along the face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Chamfer {
    /// The same distance on both faces.
    Equal { distance: f64 },
    /// `first` on `first_face`, one of the edge's faces, and `second` on
    /// the other.
    Distances {
        first: f64,
        second: f64,
        first_face: Name,
    },
    /// `distance` on `face`, one of the edge's faces, and the chamfer at
    /// `angle` (radians, in `(0, π/2]`) to that face.
    DistanceAngle {
        distance: f64,
        angle: f64,
        face: Name,
    },
}

/// One edge to blend, named by its stable name.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeBlend {
    pub edge: Name,
    pub kind: BlendKind,
}

/// Blends the edges of `body` named in `blends`: a new body (the input is
/// untouched) and the journal of what happened to names.
///
/// Each edge is rounded by a rolling-ball fillet, or bevelled by a
/// chamfer, where it is convex and filled where it is concave. Edges
/// meeting tangentially must be blended alike and form chains. At a
/// vertex a blend ends where the other faces there cut it off, runs on
/// into a tangent blended edge, or meets the blends of the other edges
/// there: fillets of one size bending one way in a ball, a larger one or
/// the only one bending its way rolled over by the other two, two of
/// three edges trimming each other, three chamfers mitred. Refusals are
/// [`Error::InvalidBlend`], before anything is changed.
///
/// A sheet's inner edges are blended as a solid's are: a ball touching
/// both faces lies in the wedge between them under a half turn, so each
/// edge has one fillet and one chamfer whichever way the sheet's normals
/// point. Where a blended edge ends at the sheet's boundary
/// (a vertex of it and two laminar edges, one on each of its faces,
/// lying in one plane) the blend ends in that plane, in a laminar end
/// edge. Laminar edges themselves are not blended (`Unsupported`).
///
/// The input must pass [`crate::check::check`] (debug builds assert it).
pub fn blend(key: OpKey, body: &Body, blends: &[EdgeBlend]) -> Result<(Body, Journal), Error> {
    blend_with(key, body, blends, &Work::unlimited())
}

/// [`blend`] under `work`: refused with `Cancelled` or `BudgetExceeded`
/// when it stops, building nothing.
pub fn blend_with(
    key: OpKey,
    body: &Body,
    blends: &[EdgeBlend],
    work: &Work,
) -> Result<(Body, Journal), Error> {
    if cfg!(debug_assertions) {
        let faults = crate::check::unsound(body);
        assert!(faults.is_empty(), "a blend's input is invalid: {faults:?}");
    }
    crate::work::run(work, |m| neutral_in(key, body, blends, m))
}

/// [`blend_in`] under the neutral key, on names that depend on the body's
/// arrays alone, named as `key` names it (ryukei 31.C, #1711): every tie
/// the blend breaks by name (a chain's rail face, the order specs,
/// chains, corners, trims, mitres and rolls are taken in) is broken by
/// slot. [`blend_with`] and a blend edit's re-blend (#1927) both run it.
pub(crate) fn neutral_in(
    key: OpKey,
    body: &Body,
    blends: &[EdgeBlend],
    m: &Meter,
) -> Result<(Body, Journal), Error> {
    use crate::name::neutral;
    let to = neutral::index_names(body);
    let at = |n: Name| to.get(&n).copied().unwrap_or(n);
    let nb = body
        .renamed(at)
        .ok_or(Error::Topology(TopologyError::Inconsistent))?;
    let nblends: Vec<EdgeBlend> = blends.iter().map(|b| b.renamed(&at)).collect();
    let nk = neutral::blend_key();
    let from: BTreeMap<Name, Name> = to.iter().map(|(o, n)| (*n, *o)).collect();
    neutral::wrapped_from(
        key,
        nk,
        &from,
        &[&nb],
        || blend_in(nk, &nb, &nblends, m).map(|(b, j)| (b, j, ())),
        |(), _| (),
    )
    .map(|(b, j, ())| (b, names::in_name_order(&j)))
}

impl EdgeBlend {
    /// The blend with every name it holds mapped by `f`.
    pub(crate) fn renamed(&self, f: &dyn Fn(Name) -> Name) -> EdgeBlend {
        let kind = match self.kind {
            BlendKind::Chamfer(Chamfer::Distances {
                first,
                second,
                first_face,
            }) => BlendKind::Chamfer(Chamfer::Distances {
                first,
                second,
                first_face: f(first_face),
            }),
            BlendKind::Chamfer(Chamfer::DistanceAngle {
                distance,
                angle,
                face,
            }) => BlendKind::Chamfer(Chamfer::DistanceAngle {
                distance,
                angle,
                face: f(face),
            }),
            k => k,
        };
        EdgeBlend {
            edge: f(self.edge),
            kind,
        }
    }
}

pub(crate) fn blend_in(
    key: OpKey,
    body: &Body,
    blends: &[EdgeBlend],
    meter: &Meter,
) -> Result<(Body, Journal), Error> {
    let specs = spec::resolve(body, blends)?;
    let mut chains = chain::chains(body, &specs)?;
    let (stages, rolled) = stage::stages(body, &specs, &chains)?;
    if rolled.is_empty() {
        // A chain whose rail face was a free choice (no smooth join) is
        // tried on its other face where its first overflows (#1711).
        let mut flipped: BTreeSet<usize> = BTreeSet::new();
        let mut first: Option<Error> = None;
        loop {
            match once(key, body, &specs, &chains, meter) {
                Ok((out, journal, _)) => return Ok((out, journal)),
                Err(Error::InvalidBlend(BlendError::Overflow { edge, face })) => {
                    let e = Error::InvalidBlend(BlendError::Overflow { edge, face });
                    let first = first.get_or_insert(e.clone());
                    let Some(ci) = chains.iter().position(|c| {
                        c.edges.iter().any(|&(k, _)| specs[k].name == edge)
                            && !c
                                .classes
                                .iter()
                                .any(|x| matches!(x, chain::Class::SmoothJoin { .. }))
                    }) else {
                        return Err(first.clone());
                    };
                    if !flipped.insert(ci) {
                        return Err(first.clone());
                    }
                    // With no smooth join the chain has one rail face
                    // (#1786's switches happen only at smooth joins);
                    // every edge moves to its other face.
                    let c = &chains[ci];
                    let other: Vec<_> = c
                        .edges
                        .iter()
                        .enumerate()
                        .map(|(p, &(k, _))| specs[k].faces[1 - c.rail_side_at(&specs, p)])
                        .collect();
                    chains[ci].rail_faces = other;
                }
                Err(e) => return Err(first.unwrap_or(e)),
            }
        }
    }
    // Stage by stage, each blending the body the one before left, with
    // the end curves at rolled corners joining the edges rolling over
    // them.
    let before: BTreeSet<Name> = names_of(body);
    let mut out = body.clone();
    let mut journals = Vec::new();
    let mut aliases: BTreeMap<Name, Name> = BTreeMap::new();
    let mut extra: Vec<(usize, EdgeBlend)> = Vec::new();
    let last = stages.iter().copied().max().unwrap_or(0);
    for s in 0..=last {
        let mut now: Vec<EdgeBlend> = specs
            .iter()
            .zip(&stages)
            .filter(|&(_, &t)| t == s)
            .map(|(x, _)| EdgeBlend {
                edge: x.name,
                kind: x.kind,
            })
            .collect();
        now.extend(extra.iter().filter(|(t, _)| *t == s).map(|(_, b)| *b));
        let k = if s == 0 {
            key
        } else {
            OpKey(
                Name::derive(
                    key,
                    Role::Blend(BlendRole::Face),
                    &[Name::from_u128(s as u128)],
                )
                .to_u128(),
            )
        };
        let sp = spec::resolve(&out, &now)?;
        let ch = chain::chains(&out, &sp)?;
        let (next, journal, ends) = once(k, &out, &sp, &ch, meter)?;
        for r in rolled.iter().filter(|r| stages[r.first] == s) {
            let v = body.vertices[r.vertex].name;
            let Some(&(_, end)) = ends.iter().find(|(x, _)| *x == v) else {
                return Err(BlendError::Unsupported { at: v }.into());
            };
            aliases.insert(end, v);
            let kind = specs[r.later[0]].kind;
            extra.push((stages[r.later[0]], EdgeBlend { edge: end, kind }));
        }
        journals.push(journal);
        out = next;
    }
    Ok((out, stage::compose(&before, &journals, &aliases)))
}

/// What a flip whose chain can't be partialled answers (#1858 item 2):
/// the meter's own stop (a cancel or the budget) answers for itself;
/// any other refusal of the flip is `None`, so the chain's first
/// refusal stands.
fn flip_failed(e: Error, meter: &Meter) -> Option<Error> {
    let stopped = meter.halted() || matches!(e, Error::Cancelled | Error::BudgetExceeded { .. });
    stopped.then_some(e)
}

/// The end edges a stage made, by the names of the vertices taken away
/// there.
type Ends = Vec<(Name, Name)>;

/// One stage of a blend: every refusal before anything is built, then
/// the rebuild, its names and the checks. Returns the body, the journal,
/// and the end edges by the names of the vertices taken away there.
fn once(
    key: OpKey,
    body: &Body,
    specs: &[spec::Spec],
    chains: &[chain::Chain],
    meter: &Meter,
) -> Result<(Body, Journal, Ends), Error> {
    if let Some(at) = chains.iter().find_map(|c| {
        c.vertices
            .iter()
            .zip(&c.classes)
            .find(|(_, class)| matches!(class, chain::Class::Rolled { .. }))
            .map(|(&v, _)| body.vertices[v].name)
    }) {
        return Err(BlendError::Unsupported { at }.into());
    }
    let partials: Vec<Result<Vec<plan::Partial>, Error>> =
        meter.par_map(chains, |meter, c| plan::partials(body, specs, c, meter));
    let partials = partials.into_iter().collect::<Result<Vec<_>, _>>()?;
    let corners = corner::corners(body, specs, chains)?;
    let trims = trim::trims(body, specs, chains, &partials, meter)?;
    let mitres = mitre::mitres(body, specs, chains, &partials, meter)?;
    let near = Near {
        corners: &corners,
        trims: &trims,
        mitres: &mitres,
    };
    // Each chain's partials, handed to its task once.
    type Job<'c> = (usize, &'c chain::Chain, Mutex<Option<Vec<plan::Partial>>>);
    let jobs: Vec<Job> = chains
        .iter()
        .zip(partials)
        .enumerate()
        .map(|(ci, (c, parts))| (ci, c, Mutex::new(Some(parts))))
        .collect();
    let plans: Vec<Result<plan::Plan, Error>> = meter.par_map(&jobs, |meter, (ci, c, parts)| {
        let parts = parts
            .lock()
            .expect("a chain's partials")
            .take()
            .expect("taken once");
        plan::finish(body, specs, c, *ci, parts, &near, meter)
    });
    // A chain free to rail on either face whose rail ran off one end, the
    // other face's cut running on there (#1786 item 2), rails on the other
    // face instead: tried only where it failed, so nothing that builds
    // changes.
    let mut chains: Vec<chain::Chain> = chains.to_vec();
    let mut plans = plans;
    for (ci, p) in plans.iter_mut().enumerate() {
        let Err(Error::InvalidBlend(BlendError::Overflow { .. })) = p else {
            continue;
        };
        let Some(flipped) = chains[ci].flipped(specs) else {
            continue;
        };
        let parts = match plan::partials(body, specs, &flipped, meter) {
            Ok(parts) => parts,
            Err(e) => match flip_failed(e, meter) {
                Some(e) => return Err(e),
                None => continue,
            },
        };
        if let Ok(q) = plan::finish(body, specs, &flipped, ci, parts, &near, meter) {
            *p = Ok(q);
            chains[ci] = flipped;
        }
    }
    let chains = &chains[..];
    let plans = plans.into_iter().collect::<Result<Vec<_>, _>>()?;
    overflow::check(body, specs, chains, &plans, &near)?;
    let mut out = body.clone();
    let made = build::build(&mut out, key, specs, chains, &plans, &near, meter)?;
    let journal = names::name(&mut out, key, &made);
    if cfg!(debug_assertions) {
        let faults = crate::check::unsound_made(&out, body);
        assert!(faults.is_empty(), "a blend's result is invalid: {faults:?}");
    } else if !crate::check::check_topology(&out).is_empty() {
        return Err(Error::Topology(TopologyError::Inconsistent));
    }
    let ends = made
        .ends
        .iter()
        .map(|&(e, _, _, v)| (v, out.edges[e].name))
        .collect();
    Ok((out, journal, ends))
}

/// The places where chains meet: ball corners, trims and mitres.
pub(crate) struct Near<'a> {
    pub(crate) corners: &'a [corner::BallCorner],
    pub(crate) trims: &'a [trim::Trim],
    pub(crate) mitres: &'a [mitre::Mitre],
}

/// Every face, edge and vertex name of a body.
fn names_of(body: &Body) -> BTreeSet<Name> {
    body.faces()
        .map(EntityId::Face)
        .chain(body.edges().map(EntityId::Edge))
        .chain(body.vertices().map(EntityId::Vertex))
        .filter_map(|x| body.name_of(x))
        .collect()
}

/// The edges reachable from `edge` through vertices where an edge meets
/// exactly one other tangentially, in order along the chain: from one end
/// to the other for an open chain, from `edge` along its direction for a
/// closed one. A blend refuses a blended edge that meets an unblended
/// one tangentially ([`BlendError::OpenTangentChain`]); ryucad offers to
/// blend the whole chain instead. Fails with `DeadEntity` for an edge
/// that is not live.
pub fn tangent_chain(body: &Body, edge: EdgeId) -> Result<Vec<EdgeId>, Error> {
    chain::tangent_chain(body, edge)
}

/// As [`tangent_chain`], for a blend of `kind`: past edges tangent within
/// the kernel's resolution, edges kinked by less than `TOUCH_TOLERANCE`
/// over the blend's size (a fillet's radius, a chamfer's larger setback)
/// run on too, as the blend itself joins them (ryukei 32.B, #1786: a
/// sketch's tangent points written to four decimals). Fails with
/// `DeadEntity` for an edge that is not live.
pub fn tangent_chain_for(
    body: &Body,
    edge: EdgeId,
    kind: &BlendKind,
) -> Result<Vec<EdgeId>, Error> {
    chain::tangent_chain_within(body, edge, kind.reach())
}

/// The smallest kink, in radians, between two edges leaving `vertex`
/// nearly in line (running on from each other), when they don't meet
/// tangentially within the kernel's resolution: how far a sketch's
/// near-tangent curves miss. `None` where no two edges there run on from
/// each other within a hundredth of a radian, or for a dead vertex. The
/// bound is certified (`|a × b|` in interval arithmetic), so it is the
/// same on every platform.
pub fn kink_at(body: &Body, vertex: crate::topo::VertexId) -> Option<f64> {
    body.vertex(vertex)?;
    let dirs: Vec<_> = body
        .vertex_edges(vertex)
        .into_iter()
        .filter_map(|e| convex::leaving(body, e, vertex))
        .collect();
    let mut least: Option<f64> = None;
    for (i, a) in dirs.iter().enumerate() {
        for b in &dirs[i + 1..] {
            if a.0.get().dot(b.0.get()) >= 0.0 || convex::tangent_directions(a.0, b.0, a.1 + b.1) {
                continue;
            }
            let k = convex::kink(a.0, b.0);
            if k <= 1e-2 && least.is_none_or(|l| k < l) {
                least = Some(k);
            }
        }
    }
    least.map(crate::math::asin)
}

/// The length of `edge`'s shortest piece (between knots of its spline)
/// where that is too short for a fillet or an offset of `radius` to be
/// certified along it (ryukei 38.B, #1952): what to tell of a refusal
/// there that the radius didn't cause. `None` where no piece is that
/// short, where the rest of the edge bends as tightly as `radius` itself
/// (read at each piece's ends and middle), for a curve that isn't a
/// spline, or for a dead edge.
pub fn short_span(body: &Body, edge: EdgeId, radius: f64) -> Option<f64> {
    let e = body.edge(edge)?;
    let crate::geom::Curve::Nurbs(n) = body.curve(e.curve)? else {
        return None;
    };
    let [t0, t1] = e.interval;
    let mut at = vec![t0];
    at.extend(n.knots().knots().iter().filter(|&&k| t0 < k && k < t1));
    at.push(t1);
    let least = crate::geom::pipe::least_span(radius);
    let (mut short, mut tight) = (None::<f64>, 0.0f64);
    for w in at.windows(2) {
        let m = 0.5 * (w[0] + w[1]);
        let length = (w[1] - w[0]) * n.eval(m).d1.length();
        if length < least {
            short = Some(short.map_or(length, |s| s.min(length)));
        } else {
            for t in [w[0], m, w[1]] {
                tight = tight.max(n.curvature(t).unwrap_or(0.0));
            }
        }
    }
    short.filter(|_| radius * tight < 1.0)
}

#[cfg(test)]
mod sheet_tests;
#[cfg(test)]
pub(crate) mod tests;
