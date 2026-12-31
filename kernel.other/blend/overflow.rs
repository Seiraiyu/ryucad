//! Overflow: every rail and end curve stays inside the face it lies on.
//!
//! Each new curve is met with the edges of its face in the face's
//! parameter plane ([`crate::geom::intersect2`]), shifted by whole
//! periods where the surface has them. A curve may touch only at its
//! ends, and only the edges it is meant to end on there: a rail its cut
//! at an end or the smooth edge at a smooth join, an end curve the two
//! cuts beside its vertex. The blended edges themselves are left out,
//! since they become rails. New curves on one face may not meet either,
//! except end to end, and never run along each other: rails that do take
//! the whole face between them, and leave one with no area. And no other
//! loop of the face, and no other blend's curve, may lie in a strip a
//! blend takes: a point is in a strip when it lies between its nearest
//! points on the strip's rail and on the strip's blended edges, within
//! the strip's ends. A loop that crosses a
//! rail is caught by the crossings, so one point of each tells.

use super::Near;
use super::chain::Chain;
use super::plan::{Joint, Plan};
use super::spec::Spec;
use crate::geom::intersect2::{Meet2, crossings};
use crate::geom::{Box3, Curve, Curve2, Point3};
use crate::intersect::{shifted, shifts};
use crate::name::Name;
use crate::tol::LINEAR_RESOLUTION;
use crate::topo::{Body, EdgeId, FaceId, FinId};
use crate::{BlendError, Error};
use std::collections::{BTreeMap, BTreeSet};

/// A new curve on a face.
struct Item<'a> {
    face: FaceId,
    curve: &'a Curve,
    /// The curve's own parameters it covers.
    interval: [f64; 2],
    pcurve: (&'a Curve2, [f64; 2]),
    tolerance: f64,
    /// Edges it may touch at its ends.
    allowed: Vec<EdgeId>,
    /// Edges it may cross anywhere: a capped trim's sharp edge, which the
    /// narrow blend's rail on its other face carries on past (#1816).
    through: Vec<EdgeId>,
    /// The blended edge it belongs to, for the error.
    edge: Name,
    /// The chain it belongs to.
    chain: usize,
    /// For a rail, the blended edges the strip it bounds runs along.
    strip: Vec<EdgeId>,
}

impl Item<'_> {
    fn ends(&self) -> [Point3; 2] {
        self.interval.map(|t| self.curve.point(t))
    }

    /// Whether it is one point: the rail of a ball that stands still, on
    /// the flat face. It lies where its neighbours' rails end, so nothing
    /// is met with it, but the strip it bounds is the ball's.
    fn point(&self) -> bool {
        self.interval[0] == self.interval[1]
    }

    fn range2(&self) -> [f64; 2] {
        let m = self.pcurve.1;
        self.interval.map(|t| m[0] + m[1] * t)
    }

    /// The pcurve's range less, at each end, the stretch over which a
    /// curve touching an edge there tangentially stays within the
    /// tolerances of it: ten times `sqrt(2 × size × tolerance)`, the
    /// size about its length. `None` for a curve with nothing it may end
    /// on.
    fn inner(&self) -> Option<[f64; 2]> {
        if self.allowed.is_empty() {
            return None;
        }
        let [a, b] = self.interval;
        let [p, q] = self.ends();
        let size = p.distance(self.curve.point((a + b) / 2.0)) + q.distance(p);
        let s = 10.0 * (2.0 * size * self.tolerance.max(LINEAR_RESOLUTION)).sqrt();
        let speed = |t: f64| self.curve.eval(t).d1.length();
        let (va, vb) = (speed(a), speed(b));
        if !(va > 0.0 && vb > 0.0) {
            return None;
        }
        let dir = (b - a).signum();
        let [a2, b2] = [a + dir * s / va, b - dir * s / vb];
        if (b2 - a2) * dir <= 0.0 {
            return None;
        }
        let m = self.pcurve.1;
        Some([m[0] + m[1] * a2, m[0] + m[1] * b2])
    }

    fn bounds(&self) -> Box3 {
        let [a, b] = self.interval;
        self.curve.bounds([a.min(b), a.max(b)]).grow(self.tolerance)
    }
}

/// Fails with `Overflow` where a blend's rail or end curve leaves its
/// face, crosses another blend's, or takes in another loop of its face,
/// and `Uncertain` where a meeting can't be certified.
pub(crate) fn check(
    body: &Body,
    specs: &[Spec],
    chains: &[Chain],
    plans: &[Plan],
    near: &Near,
) -> Result<(), Error> {
    let trims = near.trims;
    // Where curves of different chains may meet, end to end.
    let mut feet: Vec<Point3> = near.corners.iter().flat_map(|c| c.feet).collect();
    feet.extend(trims.iter().flat_map(|t| [t.q, t.p, t.g()]));
    feet.extend(near.mitres.iter().flat_map(|m| m.q));
    let mut items: Vec<Item> = Vec::new();
    let mut blended: BTreeSet<EdgeId> = BTreeSet::new();
    for (ci, (chain, plan)) in chains.iter().zip(plans).enumerate() {
        for &(k, _) in &chain.edges {
            blended.insert(specs[k].edge);
        }
        let ends: Vec<(usize, [EdgeId; 2])> = plan
            .joints
            .iter()
            .enumerate()
            .filter_map(|(vi, j)| match j {
                Joint::End { crossings, .. }
                | Joint::Fan { crossings, .. }
                | Joint::Open { crossings, .. } => Some((vi, [crossings[0].cut, crossings[1].cut])),
                _ => None,
            })
            .collect();
        let smooth: Vec<EdgeId> = plan
            .joints
            .iter()
            .filter_map(|j| match j {
                Joint::SmoothJoin { smooth, .. } => Some(*smooth),
                _ => None,
            })
            .collect();
        // At a switch (see [`Chain::switches`]) the rail face's rail of the
        // segment before ends on the smooth edge.
        let switched: Vec<EdgeId> = chain
            .switches()
            .into_iter()
            .filter_map(|vi| match plan.joints[vi] {
                Joint::SmoothJoin { smooth, .. } => Some(smooth),
                _ => None,
            })
            .collect();
        // Where the rail face's cut ran on (#1786 item 2), its rail may
        // pass the cut it ran on from.
        let ran: Vec<EdgeId> = plan
            .joints
            .iter()
            .filter_map(|j| match j {
                Joint::Fan { run: Some(r), .. } => Some(r.cut),
                _ => None,
            })
            .collect();
        // A capped trim's narrow blend's rail on its other face runs on
        // past the sharp edge, onto that face carried on (#1816).
        let through: Vec<(FaceId, EdgeId)> = trims
            .iter()
            .filter(|t| t.capped && t.ends[0].chain == ci)
            .map(|t| (t.ends[0].face, t.sharp))
            .collect();
        // A trimmed blend's rails may end on the sharp edge there.
        let sharp: Vec<EdgeId> = trims
            .iter()
            .filter(|t| t.ends.iter().any(|e| e.chain == ci))
            .map(|t| t.sharp)
            .collect();
        for seg in &plan.segments {
            let edge = specs[chain.edges[seg.edges[0]].0].name;
            for side in 0..2 {
                let mut allowed: Vec<EdgeId> = ends.iter().map(|(_, c)| c[side]).collect();
                allowed.extend(&sharp);
                if side == 1 {
                    allowed.extend(&smooth);
                } else {
                    allowed.extend(&switched);
                    allowed.extend(&ran);
                }
                let rail = &seg.rails[side];
                items.push(Item {
                    face: seg.faces[side],
                    curve: &rail.curve,
                    interval: seg.intervals[side],
                    pcurve: (&rail.pcurve.0, rail.pcurve.1),
                    tolerance: rail.tolerance,
                    allowed,
                    through: through
                        .iter()
                        .filter(|(f, _)| *f == seg.faces[side])
                        .map(|&(_, e)| e)
                        .collect(),
                    edge,
                    chain: ci,
                    strip: seg
                        .edges
                        .iter()
                        .map(|&p| specs[chain.edges[p].0].edge)
                        .collect(),
                });
            }
        }
        for (vi, cuts) in &ends {
            let seg = if *vi == 0 {
                &plan.segments[0]
            } else {
                &plan.segments[plan.segments.len() - 1]
            };
            let edge = specs[chain.edges[seg.edges[0]].0].name;
            match &plan.joints[*vi] {
                Joint::End {
                    face,
                    curve,
                    crossings,
                } => {
                    // A capped end's cut carried on past its vertex (#1758)
                    // must stay inside the rail's face: the end face's
                    // extension crosses nothing there.
                    let v = body.vertices[chain.vertices[*vi]].point;
                    for (side, x) in crossings.iter().enumerate() {
                        if !x.capped {
                            continue;
                        }
                        let e = &body.edges[x.cut];
                        let c = &body.curves[e.curve];
                        let [t0, t1] = e.interval;
                        let tv = if c.point(t0).distance(v) <= c.point(t1).distance(v) {
                            t0
                        } else {
                            t1
                        };
                        let f = seg.faces[side];
                        let Some(pc) = body
                            .edge_fins(x.cut)
                            .find(|&g| body.loops[body.fins[g].loop_].face == f)
                            .and_then(|g| body.fins[g].pcurve)
                        else {
                            return Err(BlendError::Uncertain { at: edge }.into());
                        };
                        items.push(Item {
                            face: f,
                            curve: c,
                            interval: [tv.min(x.at), tv.max(x.at)],
                            pcurve: (&body.curves2[pc.curve], pc.map),
                            tolerance: e.tolerance.get(),
                            allowed: vec![x.cut],
                            through: Vec::new(),
                            edge,
                            chain: ci,
                            strip: Vec::new(),
                        });
                    }
                    items.push(Item {
                        face: *face,
                        curve: &curve.curve,
                        interval: curve.interval,
                        pcurve: (&curve.pcurves[1].0, curve.pcurves[1].1),
                        tolerance: curve.tolerance,
                        allowed: cuts.to_vec(),
                        through: Vec::new(),
                        edge,
                        chain: ci,
                        strip: Vec::new(),
                    });
                }
                Joint::Fan {
                    faces,
                    edges,
                    curves,
                    ..
                } => {
                    for (k, curve) in curves.iter().enumerate() {
                        items.push(Item {
                            face: faces[k],
                            curve: &curve.curve,
                            interval: curve.interval,
                            pcurve: (&curve.pcurves[1].0, curve.pcurves[1].1),
                            tolerance: curve.tolerance,
                            allowed: vec![edges[k], edges[k + 1]],
                            through: Vec::new(),
                            edge,
                            chain: ci,
                            strip: Vec::new(),
                        });
                    }
                }
                // An open end's curve lies on no face but the blend's.
                Joint::Open { .. } => {}
                _ => unreachable!("an end"),
            }
        }
    }
    for t in trims {
        if let Some((e, _)) = &t.end {
            let wide = &t.ends[1];
            items.push(Item {
                face: t.ends[0].face,
                curve: &e.curve,
                interval: e.interval,
                pcurve: (&e.pcurves[1].0, e.pcurves[1].1),
                tolerance: e.tolerance,
                allowed: vec![t.sharp],
                through: Vec::new(),
                edge: specs[wide.spec].name,
                chain: wide.chain,
                strip: Vec::new(),
            });
        }
    }
    let mut by_face: BTreeMap<FaceId, Vec<usize>> = BTreeMap::new();
    for (i, it) in items.iter().enumerate() {
        by_face.entry(it.face).or_default().push(i);
    }
    for (&face, list) in &by_face {
        let overflow = |it: &Item| -> Error {
            BlendError::Overflow {
                edge: it.edge,
                face: body.faces[face].name,
            }
            .into()
        };
        let edges = face_edges(body, face, &blended);
        let curves: Vec<usize> = list
            .iter()
            .copied()
            .filter(|&i| !items[i].point())
            .collect();
        for &i in &curves {
            let it = &items[i];
            let bx = it.bounds();
            for &(g, fin) in &edges {
                let e = &body.edges[g];
                let gc = &body.curves[e.curve];
                if !gc
                    .bounds(e.interval)
                    .grow(e.tolerance.get())
                    .intersects(&bx)
                {
                    continue;
                }
                let Some(pc) = body.fins[fin].pcurve else {
                    return Err(BlendError::Uncertain { at: it.edge }.into());
                };
                let range = e.interval.map(|t| pc.param(t));
                let c2 = &body.curves2[pc.curve];
                let reach = 10.0 * (it.tolerance + e.tolerance.get());
                // A curve ending tangentially on an edge (an end curve on
                // its end face, where the ball touches the face beside it)
                // meets it at a point rounding moves along the tangent by
                // up to `sqrt(2 × size × reach)`: the touch rule's wedge.
                // The meeting isn't judged tangent: any meeting with an
                // edge the curve may end on within the wedge of an end is
                // its end, so a second true crossing of that edge that
                // close (about half a millimetre along a 100 mm rail)
                // passes too.
                let size = {
                    let b = it.bounds();
                    b.min().distance(b.max())
                };
                let wedge = reach.max(crate::math::sqrt(2.0 * size * reach));
                for p in meets(body, face, (it.pcurve.0, it.range2()), (c2, range))
                    .or_else(|| {
                        // Rounding can't settle a tangent touch where the
                        // curve ends on an edge it may end on: leave out
                        // the stretch where the two stay that close.
                        let inner = it.inner()?;
                        meets(body, face, (it.pcurve.0, inner), (c2, range))
                    })
                    .ok_or(BlendError::Uncertain { at: it.edge })?
                    .into_iter()
                    .flat_map(|m| m.points)
                {
                    let at_end = it.ends().iter().any(|q| q.distance(p) <= wedge);
                    if !(at_end && it.allowed.contains(&g)) && !it.through.contains(&g) {
                        return Err(overflow(it));
                    }
                }
            }
        }
        for (x, &i) in curves.iter().enumerate() {
            for &j in &curves[x + 1..] {
                let (a, b) = (&items[i], &items[j]);
                if !a.bounds().intersects(&b.bounds()) {
                    continue;
                }
                let reach = 10.0 * (a.tolerance + b.tolerance);
                let met = meets(
                    body,
                    face,
                    (a.pcurve.0, a.range2()),
                    (b.pcurve.0, b.range2()),
                )
                .ok_or(BlendError::Uncertain { at: a.edge })?;
                if met.iter().any(|m| m.along > reach) {
                    return Err(overflow(a));
                }
                for p in met.into_iter().flat_map(|m| m.points) {
                    let end_of = |it: &Item| it.ends().iter().any(|q| q.distance(p) <= reach);
                    let corner = feet.iter().any(|q| q.distance(p) <= reach);
                    if !((a.chain == b.chain || corner) && end_of(a) && end_of(b)) {
                        return Err(overflow(a));
                    }
                }
            }
        }
        // Another loop of the face, or another chain's curve, inside a
        // strip a blend takes.
        for &i in list {
            let it = &items[i];
            if it.strip.is_empty() {
                continue;
            }
            let mut points: Vec<Point3> = Vec::new();
            for l in body.face_loops(face) {
                let skip = body.loop_fins(l).any(|f| {
                    let g = body.fins[f].edge;
                    blended.contains(&g) || items.iter().any(|x| x.allowed.contains(&g))
                });
                if skip {
                    continue;
                }
                let v = match body.loops[l].vertex {
                    Some(v) => v,
                    None => body.start_of(body.loops[l].first_fin.expect("a loop of fins")),
                };
                points.push(body.vertices[v].point);
            }
            for &j in list {
                if items[j].chain != it.chain {
                    let [a, b] = items[j].interval;
                    points.push(items[j].curve.point((a + b) / 2.0));
                }
            }
            if points.iter().any(|&q| in_strip(body, it, q)) {
                return Err(overflow(it));
            }
        }
    }
    Ok(())
}

/// Whether `q` is in the strip a rail bounds: between its nearest points
/// on the rail and on the strip's blended edges (the section through it),
/// not beyond the strip's ends.
fn in_strip(body: &Body, rail: &Item, q: Point3) -> bool {
    let nearest_to = |c: &Curve, [a, b]: [f64; 2], q: Point3| -> (Point3, bool) {
        let mut t = c.project(q).param;
        if let Some(period) = c.period() {
            t += ((a.min(b) - t) / period).ceil() * period;
        }
        if (a.min(b)..=a.max(b)).contains(&t) {
            return (c.point(t), true);
        }
        // Outside, the nearer end: on a periodic curve the shift above
        // can leave `t` past the far one (#1844, a top arc's far end taken
        // for its near one, and the section run across the strip).
        let (pa, pb) = (c.point(a), c.point(b));
        let end = if pa.distance(q) <= pb.distance(q) {
            pa
        } else {
            pb
        };
        (end, false)
    };
    let (r, on_rail) = nearest_to(rail.curve, rail.interval, q);
    // The section through `q`: the rail's nearest point, and the edges'
    // nearest to that. For an exact edge the edges' nearest to `q` itself,
    // as it always was; a tolerant one (design 299) runs on a curve of its
    // own, parameterized apart from the rail, so a point the rail and the
    // edge are both round alike (a cone's apex) would take a chord across
    // the strip for its section.
    let tolerant = rail
        .strip
        .iter()
        .any(|&g| body.edges[g].tolerance.get() > crate::tol::TOUCH_TOLERANCE);
    let from = if tolerant { r } else { q };
    let mut best: Option<(f64, Point3, bool)> = None;
    for &g in &rail.strip {
        let e = &body.edges[g];
        let (p, inside) = nearest_to(&body.curves[e.curve], e.interval, from);
        let d = p.distance(q);
        if best.is_none_or(|b| d < b.0) {
            best = Some((d, p, inside));
        }
    }
    let Some((_, e, on_edge)) = best else {
        return false;
    };
    let v = e - r;
    let len2 = v.length_squared();
    if !(on_rail || on_edge) || len2 <= LINEAR_RESOLUTION * LINEAR_RESOLUTION {
        return false;
    }
    let w = q - r;
    let s = w.dot(v) / len2;
    let lateral = (w - v * s).length();
    (-1e-9..=1.0 + 1e-9).contains(&s) && lateral * lateral <= 0.25 * len2
}

/// Every edge of `face` but the blended ones, with its fin on the face.
fn face_edges(body: &Body, face: FaceId, blended: &BTreeSet<EdgeId>) -> Vec<(EdgeId, FinId)> {
    body.face_loops(face)
        .flat_map(|l| body.loop_fins(l).collect::<Vec<_>>())
        .filter(|&f| !blended.contains(&body.fins[f].edge))
        .map(|f| (body.fins[f].edge, f))
        .collect()
}

/// Where two curves on a face meet.
struct Meet {
    /// The point, or the two ends of the stretch they share.
    points: Vec<Point3>,
    /// How far they run along each other: the longest chord between the
    /// stretch's ends and its middle, so a whole turn isn't read as a
    /// point. Zero at a point.
    along: f64,
}

/// Where two curves in `face`'s parameter plane meet, on the first's
/// image, every shift by whole periods tried. `None` where a meeting
/// can't be certified.
fn meets(
    body: &Body,
    face: FaceId,
    a: (&Curve2, [f64; 2]),
    b: (&Curve2, [f64; 2]),
) -> Option<Vec<Meet>> {
    let surface = &body.surfaces[body.faces[face].surface];
    let (pu, pv) = surface.periods();
    let at = |t: f64| {
        let uv = a.0.point(t);
        surface.point(uv.x, uv.y)
    };
    let mut out = Vec::new();
    for shift in shifts(a.0, a.1, b.0, b.1, [pu, pv]) {
        let moved = shifted(b.0, shift)?;
        for m in crossings(a, (&moved, b.1), LINEAR_RESOLUTION)? {
            out.push(match m {
                Meet2::Point { ta, .. } => Meet {
                    points: vec![at(ta)],
                    along: 0.0,
                },
                Meet2::Overlap { ta: [t0, t1], .. } => {
                    let (p, mid, q) = (at(t0), at(0.5 * (t0 + t1)), at(t1));
                    Meet {
                        points: vec![p, q],
                        along: p.distance(q).max(p.distance(mid)).max(mid.distance(q)),
                    }
                }
            });
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blend::tests::block;
    use crate::geom::{Circle2, Frame2, Line2, Point2, Vector2};

    /// Two rails that lie along each other are told from two that share
    /// an end, though the ends of what they share are ends of both.
    #[test]
    fn rails_along_each_other_are_told_from_ones_that_share_an_end() {
        let b = block();
        let face = b.faces().next().unwrap();
        let line = |a: [f64; 2], to: [f64; 2]| {
            let [a, to] = [a, to].map(|p| Point2::new(p[0], p[1]));
            let r = [0.0, a.distance(to)];
            (Curve2::Line2(Line2::through(a, to).unwrap()), r)
        };
        let along = |a: &(Curve2, [f64; 2]), c: &(Curve2, [f64; 2])| {
            let met = meets(&b, face, (&a.0, a.1), (&c.0, c.1)).unwrap();
            assert_eq!(met.len(), 1, "one meeting");
            met[0].along
        };
        let rail = line([0.0, 0.0], [0.5, 0.0]);
        // The same line, back again, and half of it.
        assert!((along(&rail, &line([0.5, 0.0], [0.0, 0.0])) - 0.5).abs() < 1e-12);
        assert!((along(&rail, &line([0.25, 0.0], [0.5, 0.0])) - 0.25).abs() < 1e-12);
        // Round a corner, and straight on.
        assert_eq!(along(&rail, &line([0.5, 0.0], [0.5, 0.5])), 0.0);
        assert!(along(&rail, &line([0.5, 0.0], [0.9, 0.0])) <= LINEAR_RESOLUTION);
        // A whole circle over itself: its ends are one point, and its
        // middle is a diameter off.
        let f = Frame2::new(Point2::new(0.5, 0.5), Vector2::new(1.0, 0.0), true).unwrap();
        let round = (
            Curve2::Circle2(Circle2::new(f, 0.25).unwrap()),
            [0.0, core::f64::consts::TAU],
        );
        let met = meets(&b, face, (&round.0, round.1), (&round.0, round.1)).unwrap();
        assert!(met.iter().any(|m| m.along > 0.25), "a whole turn");
    }
}
