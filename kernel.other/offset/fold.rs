//! Faces split beside their offsets' folds (ryukei 31.D, #1720).
//!
//! A face whose offset passes its focal surface in part folds: on one
//! side of a curve of its base (`det M = 0`, [`crate::geom::offset::fold`])
//! the offset is regular, past it turned. The global offset splits such a
//! face before it plans the envelope, so each part is offset one way
//! ([`crate::geom::Offset::part_new`]). The split runs beside each fold on
//! its regular side, where the least principal factor `1 − d κ` is
//! [`BESIDE`]: the cuspidal edge (the fold's offset) has a surface no
//! intersection certifies, so the regular part stops short of it, and the
//! strip between goes with the part past the fold. The parts past a fold
//! are kept as the envelope keeps faces past their focal surface whole:
//! they close it, and are dropped untested.
//!
//! Each open curve runs across the face from boundary to boundary: it is
//! cut there by SEMV, and its edge made by MEF (or MEKR between two
//! loops). A closed curve inside the face becomes a closed edge on a
//! lone vertex, the face inside it a new part. A part holding a fold is
//! past it; every other part is regular.
//!
//! Names: where the face has exactly one regular part, that part keeps
//! the face's name; every other part is `Offset(Fold)` from the face and
//! its ordinal (parts in order of their inner points' parameters), and a
//! split's edge `Offset(Fold)` from the parts on either side, sorted.

use crate::euler::{
    Corner, mef, mekr, mvr, semv, set_edge_tolerance, set_pcurve, set_vertex_tolerance,
};
use crate::geom::intersect2::{Meet2, crossings_in};
use crate::geom::offset::fold::Fold;
use crate::geom::offset::{Turn, Watch};
use crate::geom::{Curve, Curve2, NurbsCurve2, Offset, Point2, Surface};
use crate::intersect::{Place, face_rect, point_in_face};
use crate::name::{Derive, Journal, Name, OffsetRole, OpKey, Role};
use crate::tol::{LINEAR_RESOLUTION, Tolerance};
use crate::topo::{Body, EdgeId, EntityId, FaceId, Pcurve, Sense, VertexId};
use crate::work::Meter;
use crate::{Error, OffsetError};
use std::collections::BTreeMap;
use std::sync::Arc;

/// A body with its folding faces split: the body, each part's way (only
/// the parts; a face that doesn't fold isn't listed), the original face
/// each part came from, and the journal of the split.
pub(crate) struct Split {
    pub(crate) body: Body,
    pub(crate) ways: BTreeMap<FaceId, Turn>,
    pub(crate) from: BTreeMap<FaceId, Name>,
    pub(crate) journal: Journal,
}

/// The base of a face's offset may fold: the surfaces whose offsets are
/// [`Offset`]s.
fn may_fold(s: &Surface) -> bool {
    matches!(
        s,
        Surface::Nurbs(_)
            | Surface::Extrusion(_)
            | Surface::Revolution(_)
            | Surface::Sweep(_)
            | Surface::Bent(_)
    )
}

/// `body` with every face whose offset by `d` folds in part split along
/// its folds; `None` where none does. Refusals: `Uncertain` at a face
/// whose folds can't be traced, don't cross it cleanly (an end within the
/// resolution of a vertex, a fold meeting the boundary more than twice or
/// along a stretch) or whose parts' ways can't be read.
pub(crate) fn split(key: OpKey, body: &Body, d: f64, m: &Meter) -> Result<Option<Split>, Error> {
    let mut out: Option<Split> = None;
    let faces: Vec<FaceId> = body.faces().collect();
    for f in faces {
        let face = &body.faces[f];
        let s = &body.surfaces[face.surface];
        if !may_fold(s) {
            continue;
        }
        let dn = if face.sense == Sense::Forward { d } else { -d };
        // A face with no loops (a whole sphere) lies over its domain.
        let rect = match face_rect(body, f) {
            Some(r) => r,
            None if body.face_loops(f).next().is_none() => s.domain(),
            None => continue,
        };
        if rect.iter().flatten().any(|x| !x.is_finite()) {
            continue;
        }
        // Each certificate charges the cells it reads and stops with the
        // meter (ryukei 38.E); `charge` then says why.
        let watch = Watch::charging(m);
        if Offset::inverted_in(s.clone(), dn, rect, watch).is_ok() {
            continue;
        }
        charge(m, 1)?;
        let folds_over = Offset::folds_over(s, dn, rect, watch);
        charge(m, 0)?;
        if !folds_over {
            continue;
        }
        let name = face.name;
        let uncertain = || -> Error { OffsetError::Uncertain { at: name }.into() };
        // A face whose folds can't be traced is left whole: refused as
        // before, `FaceCollapses` where its offset passes its focal
        // surface in part (a spline cone's, whose fold runs into its
        // apex).
        let traced = Offset::trace_folds_beside(s.clone(), dn, rect, BESIDE, watch);
        charge(m, 0)?;
        let Ok((folds, beside)) = traced else {
            continue;
        };
        if folds.is_empty() || beside.is_empty() {
            continue;
        }
        // A fold whose offset is a point (a surface of revolution's,
        // about its axis: a cone's apex, a torus's) is no cuspidal edge:
        // refused as before (plan 1669, departure 2).
        if folds.iter().any(|g| collapses(s, dn, g)) {
            return Err(OffsetError::FaceCollapses { face: name }.into());
        }
        charge(
            m,
            folds
                .iter()
                .chain(&beside)
                .map(|g| g.steps as u64)
                .max()
                .unwrap_or(0),
        )?;
        let st = out.get_or_insert_with(|| Split {
            body: body.clone(),
            ways: BTreeMap::new(),
            from: BTreeMap::new(),
            journal: Journal::new(),
        });
        let parts = cut_face(st, key, f, &beside, m).ok_or_else(uncertain)?;
        name_parts(st, key, name, rect, &parts, &folds).ok_or_else(uncertain)?;
    }
    if let Some(st) = &out
        && !crate::check::check_topology(&st.body).is_empty()
    {
        return Err(Error::Topology(crate::TopologyError::Inconsistent));
    }
    Ok(out)
}

/// Whether fold `g` of `base` offset by `d` maps to a point: its offset
/// at seventeen points along it spans less than a thousandth of the
/// fold's own span on the base.
fn collapses(base: &Surface, d: f64, g: &Fold) -> bool {
    let [t0, t1] = g.pcurve.domain();
    let mut on = Vec::with_capacity(17);
    let mut off = Vec::with_capacity(17);
    for i in 0..=16 {
        let q = g.pcurve.point(t0 + (t1 - t0) * f64::from(i) / 16.0);
        let p = base.point(q.x, q.y);
        let Some(n) = base.normal(q.x, q.y) else {
            return false;
        };
        on.push(p);
        off.push(p + n.get() * d);
    }
    let span = |pts: &[crate::geom::Point3]| {
        pts.iter()
            .flat_map(|a| pts.iter().map(move |b| a.distance(*b)))
            .fold(0.0, f64::max)
    };
    span(&off) < 1e-3 * span(&on)
}

/// `units` charged to `m`, its stop as the error.
fn charge(m: &Meter, units: u64) -> Result<(), Error> {
    m.charge(units)
        .map_err(|_| m.stop_cause().unwrap_or(Error::Cancelled))
}

/// The least principal factor `1 − d κ` where a face is split beside its
/// folds: the regular part's offset is that far from folding at its edge,
/// so its intersections certify, and the strip between goes with the
/// part past the fold.
const BESIDE: f64 = 1.0 / 32.0;

/// The key a face's split is made under.
fn fold_key(key: OpKey, face: Name) -> OpKey {
    OpKey(Name::derive(key, Role::Offset(OffsetRole::Fold), &[face]).to_u128())
}

/// Face `f` of `st.body` cut along every fold: the parts, `f` among them.
/// `None` where a fold can't be cut cleanly.
fn cut_face(
    st: &mut Split,
    key: OpKey,
    f: FaceId,
    folds: &[Fold],
    m: &Meter,
) -> Option<Vec<FaceId>> {
    let sub = fold_key(key, st.body.faces[f].name);
    let mut parts = vec![f];
    for (i, g) in folds.iter().enumerate() {
        let k = OpKey(
            Name::derive(
                sub,
                Role::Offset(OffsetRole::Fold),
                &[Name::from_u128(i as u128)],
            )
            .to_u128(),
        );
        // The part the fold runs through: the one holding its middle.
        let [t0, t1] = g.pcurve.domain();
        let mid = g.pcurve.point((t0 + t1) / 2.0);
        let at = parts
            .iter()
            .copied()
            .find(|&p| matches!(point_in_face(&st.body, p, mid), Ok(Place::Inside)))?;
        let made = if g.closed {
            cut_closed(&mut st.body, &mut st.journal, k, at, g, m)?
        } else {
            cut_open(&mut st.body, &mut st.journal, k, at, g, m)?
        };
        if let Some(n) = made
            && !parts.contains(&n)
        {
            parts.push(n);
        }
    }
    Some(parts)
}

/// The fold's curve in space over `[s0, s1]` of its pcurve, fitted along
/// the face's surface: the curve, its pcurve by the same parameter, its
/// range and tolerance.
fn lifted(
    b: &Body,
    f: FaceId,
    pc: &NurbsCurve2,
    range: [f64; 2],
    m: &Meter,
) -> Option<crate::intersect::Lifted> {
    let s = &b.surfaces[b.faces[f].surface];
    let c2 = Curve2::Nurbs2(Arc::new(pc.clone()));
    crate::intersect::fit_along(s, &c2, [0.0, 1.0], range, m).ok()
}

/// Sets a new edge's fins' pcurves to the lift's, and its tolerance to
/// the lift's where wider than the resolution.
fn finish_edge(
    b: &mut Body,
    journal: &mut Journal,
    e: EdgeId,
    fins: [crate::topo::FinId; 2],
    lift: &crate::intersect::Lifted,
) -> Option<()> {
    for fin in fins {
        let c2 = b.add_curve2(Curve2::Nurbs2(Arc::new(lift.pcurve.clone())));
        journal.append(
            set_pcurve(
                b,
                fin,
                Some(Pcurve {
                    curve: c2,
                    map: [0.0, 1.0],
                }),
            )
            .ok()?,
        );
    }
    if lift.tolerance > LINEAR_RESOLUTION {
        let t = Tolerance::new(lift.tolerance).ok()?;
        journal.append(set_edge_tolerance(b, e, t).ok()?);
    }
    Some(())
}

/// An open fold cut across part `f`: SEMV where it crosses the loops away
/// from a vertex, then MEF (one loop) or MEKR (two). The new face, if
/// any. `None` where it doesn't cross the boundary at exactly two places.
fn cut_open(
    b: &mut Body,
    journal: &mut Journal,
    key: OpKey,
    f: FaceId,
    g: &Fold,
    m: &Meter,
) -> Option<Option<FaceId>> {
    let pc = Curve2::Nurbs2(Arc::new(g.pcurve.clone()));
    let range = g.pcurve.domain();
    let rect = face_rect(b, f)?;
    let tol = 1e-9 * (rect[0][1] - rect[0][0]).max(rect[1][1] - rect[1][0]);
    // Every place the fold crosses a loop: the edge, its parameter, the
    // fold's.
    let mut hits: Vec<(EdgeId, f64, f64)> = Vec::new();
    for l in b.face_loops(f).collect::<Vec<_>>() {
        for fin in b.loop_fins(l).collect::<Vec<_>>() {
            let p = b.fins[fin].pcurve?;
            let e = b.fins[fin].edge;
            let [t0, t1] = b.edges[e].interval;
            let c2 = b.curves2[p.curve].clone();
            for x in crossings_in((&pc, range), (&c2, [p.param(t0), p.param(t1)]), tol, m)? {
                match x {
                    Meet2::Point { ta, tb, .. } => hits.push((e, (tb - p.map[0]) / p.map[1], ta)),
                    Meet2::Overlap { .. } => return None,
                }
            }
        }
    }
    let mut ends: Vec<(VertexId, f64)> = Vec::new();
    for (e, t, s) in hits {
        let edge = &b.edges[e];
        let p = b.curves[edge.curve].point(t);
        // Near a vertex is not a clean crossing.
        for v in [edge.start, edge.end] {
            if p.distance(b.vertices[v].point)
                <= b.vertices[v].tolerance.get().max(LINEAR_RESOLUTION)
            {
                return None;
            }
        }
        if ends.iter().any(|&(_, x)| (x - s).abs() <= tol) {
            continue;
        }
        let etol = edge.tolerance;
        let (made, j) = semv(b, key, e, t, p).ok()?;
        journal.append(j);
        if etol.get() > LINEAR_RESOLUTION {
            journal.append(set_vertex_tolerance(b, made.vertex, etol).ok()?);
        }
        ends.push((made.vertex, s));
    }
    let [(va, sa), (vb, sb)] = ends[..] else {
        return None;
    };
    let ((va, sa), (vb, sb)) = if sa < sb {
        ((va, sa), (vb, sb))
    } else {
        ((vb, sb), (va, sa))
    };
    let lift = lifted(b, f, &g.pcurve, [sa, sb], m)?;
    for (v, s) in [(va, sa), (vb, sb)] {
        let gap = lift.curve.point(s).distance(b.vertices[v].point);
        if gap
            > b.vertices[v]
                .tolerance
                .get()
                .max(lift.tolerance)
                .max(LINEAR_RESOLUTION)
        {
            return None;
        }
    }
    let corner = |b: &Body, v: VertexId| {
        b.face_loops(f)
            .flat_map(|l| b.loop_fins(l).collect::<Vec<_>>())
            .find(|&fin| b.start_of(fin) == v)
    };
    let (fa, fb) = (corner(b, va)?, corner(b, vb)?);
    let cid = b.add_curve(Curve::Nurbs(Arc::new(lift.curve.clone())));
    if b.fins[fa].loop_ == b.fins[fb].loop_ {
        let (made, j) = mef(
            b,
            key,
            Corner::Before(fa),
            Corner::Before(fb),
            cid,
            [sa, sb],
        )
        .ok()?;
        journal.append(j);
        finish_edge(b, journal, made.edge, made.fins, &lift)?;
        Some(Some(if made.faces[0] == f {
            made.faces[1]
        } else {
            made.faces[0]
        }))
    } else {
        let (made, j) = mekr(
            b,
            key,
            Corner::Before(fa),
            Corner::Before(fb),
            cid,
            [sa, sb],
        )
        .ok()?;
        journal.append(j);
        finish_edge(b, journal, made.edge, made.fins, &lift)?;
        Some(None)
    }
}

/// A closed fold inside part `f`: a lone vertex at its start (MVR), then
/// MEF of the closed edge on it. The new face inside the fold.
fn cut_closed(
    b: &mut Body,
    journal: &mut Journal,
    key: OpKey,
    f: FaceId,
    g: &Fold,
    m: &Meter,
) -> Option<Option<FaceId>> {
    let range = g.pcurve.domain();
    let lift = lifted(b, f, &g.pcurve, range, m)?;
    let (ring, j) = mvr(b, key, f, lift.curve.point(range[0])).ok()?;
    journal.append(j);
    if lift.tolerance > LINEAR_RESOLUTION {
        let t = Tolerance::new(lift.tolerance).ok()?;
        journal.append(set_vertex_tolerance(b, ring.vertex, t).ok()?);
    }
    let cid = b.add_curve(Curve::Nurbs(Arc::new(lift.curve.clone())));
    let (made, j) = mef(
        b,
        key,
        Corner::Lone(ring.loop_),
        Corner::Lone(ring.loop_),
        cid,
        range,
    )
    .ok()?;
    journal.append(j);
    finish_edge(b, journal, made.edge, made.fins, &lift)?;
    Some(Some(if made.faces[0] == f {
        made.faces[1]
    } else {
        made.faces[0]
    }))
}

/// Each part's way, and the parts named. The face is split beside its
/// folds, so a part holding a fold is past it ([`Turn::Turned`] standing
/// for either way past: its offset is certified turned or inverted up to
/// its folds), and every other part is regular.
fn name_parts(
    st: &mut Split,
    key: OpKey,
    name: Name,
    rect: [[f64; 2]; 2],
    parts: &[FaceId],
    folds: &[Fold],
) -> Option<()> {
    let mut read: Vec<(Point2, FaceId, Turn)> = Vec::new();
    for &p in parts {
        let past = folds.iter().any(|g| {
            let [t0, t1] = g.pcurve.domain();
            let mid = g.pcurve.point((t0 + t1) / 2.0);
            matches!(point_in_face(&st.body, p, mid), Ok(Place::Inside))
        });
        let at = inner_point(&st.body, p, rect)?;
        read.push((at, p, if past { Turn::Turned } else { Turn::Regular }));
    }
    read.sort_by(|a, b| a.0.x.total_cmp(&b.0.x).then(a.0.y.total_cmp(&b.0.y)));
    let regular: Vec<FaceId> = read
        .iter()
        .filter(|r| r.2 == Turn::Regular)
        .map(|r| r.1)
        .collect();
    if regular.is_empty() || regular.len() == read.len() {
        return None;
    }
    let sub = fold_key(key, name);
    for (i, &(_, p, way)) in read.iter().enumerate() {
        let n = if regular == [p] {
            name
        } else {
            Name::derive(
                sub,
                Role::Offset(OffsetRole::Fold),
                &[name, Name::from_u128(i as u128)],
            )
        };
        st.body.rename(EntityId::Face(p), n);
        st.ways.insert(p, way);
        st.from.insert(p, name);
    }
    // The folds' edges by the parts on either side.
    let edges: Vec<EdgeId> = parts
        .iter()
        .flat_map(|&p| {
            st.body
                .face_loops(p)
                .flat_map(|l| st.body.loop_fins(l).collect::<Vec<_>>())
                .collect::<Vec<_>>()
        })
        .map(|fin| st.body.fins[fin].edge)
        .collect();
    // Edges by the pair of parts they part: a face split along two
    // curves into two parts (a periodic side cut twice) has two between
    // the same pair, told apart by their middles' coordinates.
    let mut seen = std::collections::BTreeSet::new();
    let mut pairs: BTreeMap<[Name; 2], Vec<([f64; 3], EdgeId)>> = BTreeMap::new();
    for e in edges {
        if !seen.insert(e) {
            continue;
        }
        let [x, y] = st.body.edge_fins(e).collect::<Vec<_>>()[..] else {
            continue;
        };
        let fa = st.body.loops[st.body.fins[x].loop_].face;
        let fb = st.body.loops[st.body.fins[y].loop_].face;
        if fa == fb || !parts.contains(&fa) || !parts.contains(&fb) {
            continue;
        }
        let mut ps = [st.body.faces[fa].name, st.body.faces[fb].name];
        ps.sort();
        let edge = &st.body.edges[e];
        let [t0, t1] = edge.interval;
        let mid = st.body.curves[edge.curve].point((t0 + t1) / 2.0);
        pairs
            .entry(ps)
            .or_default()
            .push(([mid.x, mid.y, mid.z], e));
    }
    for (ps, mut es) in pairs {
        es.sort_by(|a, b| {
            a.0[0]
                .total_cmp(&b.0[0])
                .then(a.0[1].total_cmp(&b.0[1]))
                .then(a.0[2].total_cmp(&b.0[2]))
        });
        let many = es.len() > 1;
        for (i, (_, e)) in es.into_iter().enumerate() {
            let n = if many {
                Name::derive(
                    sub,
                    Role::Offset(OffsetRole::Fold),
                    &[ps[0], ps[1], Name::from_u128(i as u128)],
                )
            } else {
                Name::derive(sub, Role::Offset(OffsetRole::Fold), &ps)
            };
            st.body.rename(EntityId::Edge(e), n);
        }
    }
    Some(())
}

/// A point inside part `p`: the first of a grid over its rect, from the
/// middle out, that lies inside it.
fn inner_point(b: &Body, p: FaceId, rect: [[f64; 2]; 2]) -> Option<Point2> {
    let prect = face_rect(b, p)
        .filter(|r| r.iter().flatten().all(|x| x.is_finite()))
        .unwrap_or(rect);
    let w = [prect[0][1] - prect[0][0], prect[1][1] - prect[1][0]];
    const N: usize = 32;
    let at = |k: usize| {
        let h = k.div_ceil(2);
        let s = if k.is_multiple_of(2) { 1.0 } else { -1.0 };
        0.5 + s * h as f64 / (N as f64 + 2.0)
    };
    (0..N)
        .flat_map(|i| (0..N).map(move |j| (i, j)))
        .map(|(i, j)| Point2::new(prect[0][0] + w[0] * at(i), prect[1][0] + w[1] * at(j)))
        .find(|&uv| matches!(point_in_face(b, p, uv), Ok(Place::Inside)))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::geom::{Ellipse2, Frame, Frame2, Vector2, Vector3};
    use crate::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, extrude};
    use core::f64::consts::PI;

    /// An elliptic prism, `a = 1`, `b = 0.6`, height `h`, keyed by `key`.
    pub(crate) fn elliptic_prism(key: OpKey, h: f64) -> Body {
        let f = Frame2::new(Point2::ORIGIN, Vector2::new(1.0, 0.0), true).unwrap();
        let profile = ValidProfile::new(Profile {
            frame: Frame::WORLD,
            loops: vec![Loop {
                key: LoopKey(1),
                segments: vec![Segment {
                    key: SegmentKey(1),
                    curve: Curve2::Ellipse2(Ellipse2::new(f, 1.0, 0.6).unwrap()),
                    t0: 0.0,
                    t1: 2.0 * PI,
                }],
            }],
        })
        .unwrap();
        extrude(key, &profile, Vector3::new(0.0, 0.0, 1.0), 0.0, h)
            .unwrap()
            .0
    }

    #[test]
    fn the_elliptic_prism_splits_in_four() {
        let names = |key: OpKey| {
            let b = elliptic_prism(OpKey(7), 1.0);
            // unmetered: a test
            let st = split(key, &b, -0.45, &Meter::free()).unwrap().unwrap();
            assert_eq!(crate::check::check(&st.body), []);
            assert_eq!(st.body.counts().faces, 6);
            assert_eq!(st.ways.len(), 4);
            let turned = st.ways.values().filter(|&&w| w == Turn::Turned).count();
            assert_eq!(turned, 2);
            let mut n: Vec<Name> = st.body.faces().map(|f| st.body.faces[f].name).collect();
            n.sort();
            n
        };
        // The same names twice; others under another key.
        assert_eq!(names(OpKey(9)), names(OpKey(9)));
        assert_ne!(names(OpKey(9)), names(OpKey(10)));
    }

    /// A whole spline ellipsoid, semi-axes `(0.8, 1, 0.6)`: the sphere's
    /// one face put on the scaled sphere's NURBS.
    pub(crate) fn ellipsoid_body(key: OpKey) -> Body {
        let (mut b, _) = crate::primitive::sphere(key, 1.0, &crate::geom::Rigid::IDENTITY).unwrap();
        let f = b.faces().next().unwrap();
        let sid = b.add_surface(crate::geom::offset::fold::tests::ellipsoid());
        let sense = b.faces[f].sense;
        crate::euler::set_surface(&mut b, f, sid, sense).unwrap();
        b
    }

    #[test]
    fn the_ellipsoid_splits_off_two_caps() {
        let b = ellipsoid_body(OpKey(7));
        // unmetered: a test
        let st = split(OpKey(9), &b, -0.4, &Meter::free()).unwrap().unwrap();
        assert_eq!(crate::check::check_topology(&st.body), []);
        assert_eq!(st.body.counts().faces, 3);
        assert_eq!(st.body.counts().edges, 2);
        let turned = st.ways.values().filter(|&&w| w == Turn::Turned).count();
        assert_eq!(turned, 2);
        // The one regular part keeps the face's name.
        let name = b.faces[b.faces().next().unwrap()].name;
        assert!(st.body.faces().any(|f| st.body.faces[f].name == name));
    }

    /// #1720: shrunk past the radius of curvature at the ends of its
    /// major axis (0.36), the prism's side offsets through its folds and
    /// the swallowtails' crossings become two straight edges.
    #[test]
    fn the_elliptic_prism_shrunk_past_its_ends_builds() {
        let b = elliptic_prism(OpKey(7), 1.0);
        let spec = crate::offset::OffsetSpec {
            distance: -0.45,
            faces: vec![],
        };
        let (o, _) = crate::offset::offset_body(OpKey(9), &b, &spec).unwrap();
        assert_eq!(crate::check::check(&o), []);
        assert_eq!(crate::check::check_intersections(&o), []);
        assert_eq!(o.counts().faces, 4, "{}", o.dump());
        for f in o.faces() {
            if let Surface::Offset(x) = &o.surfaces[o.faces[f].surface] {
                assert!(!x.passes_focal());
            }
        }
    }

    #[test]
    fn a_face_that_doesnt_fold_isnt_split() {
        let b = elliptic_prism(OpKey(7), 1.0);
        // unmetered: a test
        assert!(split(OpKey(9), &b, -0.3, &Meter::free()).unwrap().is_none());
        // unmetered: a test
        assert!(split(OpKey(9), &b, 0.3, &Meter::free()).unwrap().is_none());
    }

    /// A spline cone's fold, round its axis, maps to a point on it: no
    /// cuspidal edge, so the face is refused (plan 1669, departure 2).
    #[test]
    fn a_cones_fold_collapses_to_a_point() {
        let c = Surface::Cone(crate::geom::Cone::new(crate::geom::Frame::WORLD, 1.0, 0.4).unwrap());
        let (n, _) = c.to_nurbs([[0.0, PI], [0.0, 1.0]]).unwrap();
        let n = Surface::Nurbs(Arc::new(n));
        let rect = [[0.0, PI], [0.0, 1.0]];
        let (folds, _) =
            Offset::trace_folds_beside(n.clone(), -1.15, rect, BESIDE, Watch::of_a_test()).unwrap();
        assert!(!folds.is_empty());
        assert!(folds.iter().all(|g| collapses(&n, -1.15, g)));
        // The elliptic tube's folds are lines, which don't.
        let t = crate::geom::offset::fold::tests::elliptic_tube();
        let (folds, _) = Offset::trace_folds_beside(
            t.clone(),
            -0.45,
            [[0.0, 2.0 * PI], [0.0, 1.0]],
            BESIDE,
            Watch::of_a_test(),
        )
        .unwrap();
        assert_eq!(folds.len(), 4);
        assert!(folds.iter().all(|g| !collapses(&t, -0.45, g)));
    }
}
