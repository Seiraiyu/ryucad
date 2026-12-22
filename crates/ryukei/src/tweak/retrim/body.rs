//! The working body: the faces outside the region as they are, and every
//! face of the region as a working face (its working surface over its
//! parameter box, a sheet face of its own), laid out as one sheet. Every
//! face carries its original's name; working faces' sides and corners are
//! scaffolding.

use super::region::Region;
use super::working::Working;
use crate::geom::Box3;
use crate::geom::Vector2;
use crate::intersect::{Seam, SeamKind, Seams};
use crate::layout::{self, Boundary, Layout};
use crate::name::Derive;
use crate::name::{BooleanRole, EditRole, Name, OpKey, Role};
use crate::topo::{Body, EdgeId, EntityId, FaceId, Sense};
use crate::{Error, TweakError};
use std::collections::{BTreeMap, BTreeSet};

/// The working body and what its faces and edges stand for.
#[derive(Clone, Debug)]
pub(crate) struct WorkBody {
    pub(crate) body: Body,
    /// Each face's face in the input.
    pub(crate) origin: BTreeMap<FaceId, FaceId>,
    /// The working faces.
    pub(crate) working: BTreeSet<FaceId>,
    /// The pinned faces (plan 21.A): region faces left as they are that
    /// touch no change, copied with the outside faces. Empty unless
    /// [`WorkBody::pinning`] marked them.
    pub(crate) pinned: BTreeSet<FaceId>,
    /// Working faces whose surfaces couldn't be carried where needed.
    pub(crate) fixed: BTreeSet<FaceId>,
    /// The working faces' own sides: a kept piece using one reaches past
    /// the region.
    pub(crate) clipped: BTreeSet<EdgeId>,
    /// The frontier edges, as edges of the working body.
    // Read by the tests; the pairs read `frontier_faces`.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) frontier: BTreeSet<EdgeId>,
    /// Each frontier edge (the working body's) and its input faces.
    pub(crate) frontier_faces: BTreeMap<EdgeId, BTreeSet<FaceId>>,
    /// The names of the scaffolding: working faces' sides and corners.
    pub(crate) scaffold: BTreeSet<Name>,
}

/// A face's sheet key: unique per face within the re-trim.
pub(crate) fn sheet_key(key: OpKey, face: Name) -> OpKey {
    OpKey(Name::derive(key, Role::Edit(EditRole::Edge), &[face]).to_u128())
}

/// `face` run the other way round: under the other sense, its loops
/// reversed so they still run counterclockwise about its normal.
pub(crate) fn flipped(face: &mut layout::Face) {
    face.sense = match face.sense {
        Sense::Forward => Sense::Reversed,
        Sense::Reversed => Sense::Forward,
    };
    for l in &mut face.loops {
        if let Boundary::Arcs(uses) = l {
            uses.reverse();
            for u in uses.iter_mut() {
                u.sense = match u.sense {
                    Sense::Forward => Sense::Reversed,
                    Sense::Reversed => Sense::Forward,
                };
            }
        }
    }
}

/// The working body of `body` for `region`, its region faces on
/// `working`. A working surface whose box `sheet::from_surface` refuses
/// is `ExtensionUnsupported`; a layout that won't build (a pinch the
/// region missed) is `HealAmbiguous` naming the least region face.
pub(crate) fn work_body(
    key: OpKey,
    body: &Body,
    region: &Region,
    working: &BTreeMap<FaceId, Working>,
    m: &crate::work::Meter,
) -> Result<WorkBody, Error> {
    let mut lay = Layout::default();
    let outside: BTreeSet<FaceId> = body.faces().filter(|f| !region.faces.contains(f)).collect();
    let copied = crate::sheet::copy(&mut lay, body, &outside);
    let mut sheets = Vec::new();
    for (&f, w) in working {
        // Polled before each working sheet.
        m.poll().map_err(|_| Error::Cancelled)?;
        let name = body.faces[f].name;
        // Its fitted sides charge the meter and stop at its cancel.
        // A plane stop's cut sheet where one applied (plan 19.B).
        let s = match &w.cut {
            Some(c) => c.clone(),
            None => {
                crate::sheet::from_surface_in(sheet_key(key, name), &w.surface, w.rect, m)
                    .map_err(|_| Error::from(TweakError::ExtensionUnsupported { face: name }))?
                    .0
            }
        };
        let only: BTreeSet<FaceId> = s.faces().collect();
        let c = crate::sheet::copy(&mut lay, &s, &only);
        let k = c.faces[0].1;
        if lay.faces[k].sense != w.sense {
            flipped(&mut lay.faces[k]);
        }
        sheets.push((f, s, c));
    }
    let least = region.faces.iter().map(|&f| body.faces[f].name).min();
    let built =
        layout::build_sheet(&lay, key, Role::Boolean(BooleanRole::Merged)).map_err(|_| {
            Error::from(TweakError::HealAmbiguous {
                face: least.unwrap_or(Name::from_u128(0)),
            })
        })?;
    let mut out = built.body.clone();
    crate::sheet::name_copied(&mut out, body, &copied, &built);
    let mut origin = BTreeMap::new();
    for &(f, k) in &copied.faces {
        origin.insert(built.faces[k], f);
    }
    let mut frontier = BTreeSet::new();
    let mut frontier_faces = BTreeMap::new();
    for (&e, &g) in &copied.edges {
        if region.frontier.contains(&e) {
            let we = built.edges[&g];
            frontier.insert(we);
            frontier_faces.insert(
                we,
                body.edge_fins(e)
                    .map(|fin| body.loops[body.fins[fin].loop_].face)
                    .collect(),
            );
        }
    }
    let (mut working_faces, mut fixed, mut clipped, mut scaffold) = (
        BTreeSet::new(),
        BTreeSet::new(),
        BTreeSet::new(),
        BTreeSet::new(),
    );
    for (f, s, c) in &sheets {
        crate::sheet::name_copied(&mut out, s, c, &built);
        let wf = built.faces[c.faces[0].1];
        out.rename(EntityId::Face(wf), body.faces[*f].name);
        origin.insert(wf, *f);
        working_faces.insert(wf);
        if !working[f].extendable {
            fixed.insert(wf);
        }
        for &g in c.edges.values() {
            let e = built.edges[&g];
            clipped.insert(e);
            scaffold.insert(out.edges[e].name);
        }
        for &g in c.vertices.values() {
            scaffold.insert(out.vertices[built.vertices[&g]].name);
        }
    }
    Ok(WorkBody {
        body: out,
        origin,
        working: working_faces,
        pinned: BTreeSet::new(),
        fixed,
        clipped,
        frontier,
        frontier_faces,
        scaffold,
    })
}

/// The box a re-trim works in: its region's faces' box grown by `reach`.
pub(crate) fn region_box(body: &Body, region: &Region, reach: f64) -> Box3 {
    region
        .faces
        .iter()
        .map(|&f| region_face_box(body, f))
        .reduce(|a, b| a.union(&b))
        .expect("a region holds a face")
        .grow(reach)
}

/// A region face's box: [`crate::intersect::face_box`], except that a
/// plane's face is bounded by its edges' own pieces (an arc's, not its
/// whole ring's), a cylinder's or cone's face turning less than half
/// way round by its two end arcs over its own turn and its edges, and
/// any other face turning less than half way round each period by its
/// patch's box from its first partials' bounds (#1836). A planar face lies within its boundary's box. At a fixed turn each coordinate is linear along the axis, so
/// the end arcs' boxes hold the face. A large arc's ring reached hundreds
/// of times the face's size past it (the pedestal's R200 side arcs, ±354
/// mm for a 50 mm face), and with it every working sheet the region box
/// sizes, which then met the walls' far sides. `face_box` wherever a fin
/// has no pcurve, a loop is a lone vertex, or the rings' parameters don't
/// match the surface's.
fn region_face_box(body: &Body, f: FaceId) -> Box3 {
    use crate::geom::{Circle, Curve, Frame, Surface};
    let full = crate::intersect::face_box(body, f);
    let surface = &body.surfaces[body.faces[f].surface];
    let plane = matches!(surface, Surface::Plane(_));
    let mut spans: [Vec<[f64; 2]>; 2] = [Vec::new(), Vec::new()];
    let mut edges: Option<Box3> = None;
    for l in body.face_loops(f) {
        if body.loops[l].vertex.is_some() {
            return full;
        }
        for fin in body.loop_fins(l) {
            let fi = &body.fins[fin];
            let Some(pc) = fi.pcurve else {
                return full;
            };
            let e = &body.edges[fi.edge];
            let [s0, s1] = e.interval.map(|t| pc.param(t));
            let b = body.curves2[pc.curve].bounds([s0.min(s1), s0.max(s1)]);
            spans[0].push([b.min().x, b.max().x]);
            spans[1].push([b.min().y, b.max().y]);
            let eb = body.curves[e.curve].piece_bounds(e.interval);
            edges = Some(edges.map_or(eb, |o| o.union(&eb)));
        }
    }
    let Some(mut out) = edges else {
        return full;
    };
    // A plane's face lies within its boundary's box.
    if plane {
        return out;
    }
    let (pu, pv) = surface.periods();
    let (Some(u), Some(v)) = (cover(&spans[0], pu), cover(&spans[1], pv)) else {
        return full;
    };
    let ringed = matches!(surface, Surface::Cylinder(_) | Surface::Cone(_));
    let frame = surface.frame().filter(|_| ringed);
    let Some(frame) = frame else {
        // Any other surface: the patch over the face's parameter box,
        // within the first partials' bounds of its middle. A face turning
        // less than half way round each period lies in its boundary's
        // parameter box, so its patch holds it.
        let (su, sv) = crate::intersect::first_bound(surface, [u, v]);
        let reach = 0.5 * (su * (u[1] - u[0]) + sv * (v[1] - v[0]));
        if !reach.is_finite() {
            return full;
        }
        let mid = surface.point(0.5 * (u[0] + u[1]), 0.5 * (v[0] + v[1]));
        let patch = Box3::new(mid, mid).grow(reach * (1.0 + 1e-9) + crate::tol::LINEAR_RESOLUTION);
        return out.union(&patch);
    };
    let z = frame.z().get();
    for t in v {
        let centre = frame.origin() + z * t;
        let start = surface.point(0.0, t);
        let radius = start.distance(centre);
        if radius < crate::tol::LINEAR_RESOLUTION {
            out = out.union(&Box3::new(centre, centre));
            continue;
        }
        let Some(ring) = Frame::new(centre, z, start - centre)
            .ok()
            .and_then(|fr| Circle::new(fr, radius).ok())
            .map(Curve::Circle)
        else {
            return full;
        };
        // The ring's parameter must be the surface's turn.
        for a in [u[0], u[1], 0.5 * (u[0] + u[1])] {
            if ring.point(a).distance(surface.point(a, t)) > 1e-9 * (1.0 + radius) {
                return full;
            }
        }
        out = out.union(&ring.piece_bounds(u));
    }
    out
}

/// The least range holding every span of `spans`: their hull, or where
/// `period` is some, the least arc holding them all round it (a face's
/// fins either side of its surface's seam). `None` where that turns half
/// way round or more, or a span isn't finite.
fn cover(spans: &[[f64; 2]], period: Option<f64>) -> Option<[f64; 2]> {
    if spans.is_empty() || spans.iter().flatten().any(|x| !x.is_finite()) {
        return None;
    }
    let Some(p) = period else {
        let lo = spans.iter().map(|s| s[0]).fold(f64::INFINITY, f64::min);
        let hi = spans.iter().map(|s| s[1]).fold(f64::NEG_INFINITY, f64::max);
        return Some([lo, hi]);
    };
    // Each span from its start taken into [0, p); then the widest gap
    // between where the spans so far reach and the next one starts.
    let mut s: Vec<[f64; 2]> = spans
        .iter()
        .map(|&[a, b]| {
            let a0 = a.rem_euclid(p);
            [a0, a0 + (b - a)]
        })
        .collect();
    if s.iter().any(|x| x[1] - x[0] >= 0.5 * p) {
        return None;
    }
    s.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut reach = s[0][1];
    let mut best = (f64::NEG_INFINITY, 0usize);
    for (i, x) in s.iter().enumerate().skip(1) {
        if x[0] - reach > best.0 {
            best = (x[0] - reach, i);
        }
        reach = reach.max(x[1]);
    }
    // Round past the last span to the first.
    if s[0][0] + p - reach > best.0 {
        best = (s[0][0] + p - reach, 0);
    }
    let start = s[best.1][0];
    let len = p - best.0;
    (len < 0.5 * p).then_some([start, start + len])
}

/// `b` doubled about its middle.
pub(crate) fn doubled(b: &Box3) -> Box3 {
    let (lo, hi) = (b.min(), b.max());
    let h = (hi - lo) * 0.5;
    Box3::new(lo - h, hi + h)
}

impl WorkBody {
    /// The working body with the input faces `pins` marked pinned (plan
    /// 21.A). The caller built it over the region less them
    /// (`Region::without`), so each is a copied face standing for itself.
    pub(crate) fn pinning(mut self, pins: &BTreeSet<FaceId>) -> WorkBody {
        self.pinned = self
            .origin
            .iter()
            .filter(|&(w, i)| pins.contains(i) && !self.working.contains(w))
            .map(|(&w, _)| w)
            .collect();
        self
    }

    /// The pairs of faces the table meets, each in face order: every two
    /// working faces whose boxes meet, and each working face with each
    /// outside face it shares a frontier edge with (which imprints that
    /// edge on it). Outside faces and pinned faces are never met with
    /// each other or among themselves; each pinned face is met with each
    /// working face whose box meets its box (plan 21.A).
    pub(crate) fn pairs(&self) -> BTreeSet<(FaceId, FaceId)> {
        let b = &self.body;
        let boxes: BTreeMap<FaceId, Box3> = b.faces().map(|f| (f, grown_box(b, f))).collect();
        let mut out = BTreeSet::new();
        let list: Vec<FaceId> = self.working.iter().copied().collect();
        for (i, &a) in list.iter().enumerate() {
            for &c in &list[i + 1..] {
                if boxes[&a].intersects(&boxes[&c]) {
                    out.insert((a.min(c), a.max(c)));
                }
            }
        }
        for (&e, faces) in &self.frontier_faces {
            // The outside face across the frontier edge.
            let Some(o) = b
                .edge_fins(e)
                .map(|fin| b.loops[b.fins[fin].loop_].face)
                .find(|f| !self.working.contains(f))
            else {
                continue;
            };
            for &wf in &self.working {
                if faces.contains(&self.origin[&wf]) {
                    out.insert((wf.min(o), wf.max(o)));
                }
            }
        }
        // Each pinned face with each working face whose box meets its box
        // (plan 21.A): a working face that grows may cut it. Never with
        // another pinned face or an outside face.
        for &p in &self.pinned {
            for &a in &self.working {
                if boxes[&a].intersects(&boxes[&p]) {
                    out.insert((a.min(p), a.max(p)));
                }
            }
        }
        out
    }

    /// The held seams (design 642) as the table meets them: each one
    /// whose two faces have faces here (a working face, or an outside
    /// face as it is), as its curve, interval, tolerance, kind and the two
    /// fins' pcurves, moved by whole periods into those faces' parameter
    /// boxes ([`seam_for`]); by the pair, in face order. A working surface
    /// holds its face's surface, carried past its domain with the same
    /// parameters, so it holds the edge's curve and pcurve. In a stopped
    /// build (`stopped`), each marked so (plan 19.B). The seams of the
    /// held edges in `capped` are certified to the tolerance cap (plan
    /// 24.D): none but in the cap's one retry. Each carries whether its
    /// edge is tangent all along (`Held::smooth`, plan 26.A).
    pub(crate) fn seams(
        &self,
        input: &Body,
        held: &[super::held::Held],
        stopped: bool,
        capped: &BTreeSet<EdgeId>,
    ) -> Seams {
        let back: BTreeMap<FaceId, FaceId> = self.origin.iter().map(|(&w, &i)| (i, w)).collect();
        let mut out = Seams::new();
        for h in held {
            let (Some(&wa), Some(&wb)) = (back.get(&h.faces[0]), back.get(&h.faces[1])) else {
                continue;
            };
            let Some(mut seam) =
                seam_for(input, h.edge, (&self.body, wa), (&self.body, wb), h.kind)
            else {
                continue;
            };
            seam.stopped = stopped;
            seam.capped = capped.contains(&h.edge);
            seam.smooth = h.smooth;
            let key = if wa < wb {
                (wa, wb)
            } else {
                seam.pcurves.swap(0, 1);
                (wb, wa)
            };
            out.entry(key).or_default().push(seam);
        }
        out
    }
}

/// The seam input edge `e` makes between working-body faces `wa`
/// (standing for the face of `e`'s first fin) and `wb` (its second),
/// pcurves in that order, with kind `kind`: `None` unless `e` has two
/// fins, both with pcurves. The caller has judged the faces tangent along
/// it (`held::held_tangent`). Each pcurve is moved by whole periods so its
/// middle lies in its working face's parameter box. Task 20's guard
/// builds FTC 07's seam with it.
pub(crate) fn seam_for(
    input: &Body,
    e: EdgeId,
    wa: (&Body, FaceId),
    wb: (&Body, FaceId),
    kind: SeamKind,
) -> Option<Seam> {
    let fins: Vec<_> = input.edge_fins(e).collect();
    let [fa, fb] = fins[..] else { return None };
    let (pa, pb) = (input.fins[fa].pcurve?, input.fins[fb].pcurve?);
    let x = &input.edges[e];
    let mid = 0.5 * (x.interval[0] + x.interval[1]);
    let lift = |(body, w): (&Body, FaceId), pc: crate::topo::Pcurve| {
        let s = &body.surfaces[body.faces[w].surface];
        let (pu, pv) = s.periods();
        let rect = crate::intersect::parameter_box(body, w);
        let c2 = input.curves2[pc.curve].clone();
        let at = c2.point(pc.param(mid));
        let shift = |k: usize, p: Option<f64>, c: f64| match p {
            Some(p) => -((c - rect[k][0]) / p).floor() * p,
            None => 0.0,
        };
        let d = Vector2::new(shift(0, pu, at.x), shift(1, pv, at.y));
        crate::intersect::shifted(&c2, d).map(|c| (c, pc.map))
    };
    Some(Seam {
        curve: input.curves[x.curve].clone(),
        interval: x.interval,
        tolerance: x.tolerance.get(),
        pcurves: [lift(wa, pa)?, lift(wb, pb)?],
        kind,
        stopped: false,
        capped: false,
        smooth: false,
    })
}

/// Face `f`'s box grown by its tolerance, as `face_face` grows the boxes
/// it overlaps: a wall tangent to a pocket's corner cylinder lies 3e-17 m
/// outside the cylinder's box (NIST FTC 08, #653), and unmet, the
/// cylinder's working face ran on past the wall to its clipped side.
fn grown_box(b: &Body, f: FaceId) -> Box3 {
    crate::intersect::face_box(b, f).grow(crate::intersect::max_tolerance((b, f)))
}

#[cfg(test)]
mod tests {
    use super::super::region::region;
    use super::super::tests::{K, block, face_of};
    use super::super::working::working;
    use super::*;
    use crate::geom::Point3;
    use crate::name::FaceRole;

    #[test]
    fn kept_faces_tangent_along_a_round_record_their_seams() {
        use crate::blend::{BlendKind, EdgeBlend, blend};
        let b0 = block();
        let (px, py) = (face_of(&b0, FaceRole::PlusX), face_of(&b0, FaceRole::PlusY));
        let edge = b0
            .edges()
            .find(|&e| {
                let fs: Vec<FaceId> = b0
                    .edge_fins(e)
                    .map(|fin| b0.loops[b0.fins[fin].loop_].face)
                    .collect();
                fs.contains(&px) && fs.contains(&py)
            })
            .unwrap();
        let (b, _) = blend(
            K,
            &b0,
            &[EdgeBlend {
                edge: b0.edges[edge].name,
                kind: BlendKind::Fillet { radius: 0.1 },
            }],
        )
        .unwrap();
        let top = face_of(&b, FaceRole::PlusZ);
        let r = region(&b, &BTreeSet::from([top]));
        let bx = Box3::new(Point3::new(-0.2, -0.2, -0.2), Point3::new(1.2, 0.8, 0.6));
        let ws: BTreeMap<FaceId, Working> = r
            .faces
            .iter()
            .map(|&f| {
                (
                    f,
                    working(&b, f, None, b.faces[f].sense, true, &bx).unwrap(),
                )
            })
            .collect();
        // unmetered: a unit test.
        let w = work_body(K, &b, &r, &ws, &crate::work::Meter::free()).unwrap();
        let still = |f: FaceId| r.faces.contains(&f) && f != top;
        let held = super::super::held::held(&b, &r, &still);
        let seams = w.seams(&b, &held, false, &BTreeSet::new());
        // The round is tangent to the two sides it joins, each along a
        // line; no other kept pair is tangent along an edge.
        assert_eq!(seams.len(), 2, "{seams:?}");
        for ((x, y), list) in &seams {
            assert!(x < y);
            assert!(w.working.contains(x) && w.working.contains(y));
            assert_eq!(list.len(), 1);
            assert!(matches!(list[0].curve, crate::geom::Curve::Line(_)));
            assert!(!list[0].capped);
        }
        // Plan 24.D: the edges given are certified to the cap, the others
        // as before.
        let one = held[0].edge;
        let capped = w.seams(&b, &held, false, &BTreeSet::from([one]));
        let flags: Vec<bool> = capped.values().flatten().map(|s| s.capped).collect();
        assert_eq!(flags.iter().filter(|&&c| c).count(), 1, "{flags:?}");
        // Plan 26.A: each seam carries its held edge's class: a fillet is
        // tangent all along both its sides, and an edge held as not
        // smooth gives a seam that isn't.
        assert!(held.iter().all(|h| h.smooth));
        assert!(seams.values().flatten().all(|s| s.smooth));
        let rough: Vec<_> = held
            .iter()
            .map(|h| super::super::held::Held {
                smooth: false,
                ..*h
            })
            .collect();
        let rough = w.seams(&b, &rough, false, &BTreeSet::new());
        assert!(rough.values().flatten().all(|s| !s.smooth));
        // The top, changed, records none.
        let none = w.seams(
            &b,
            &super::super::held::held(&b, &r, &|_| false),
            false,
            &BTreeSet::new(),
        );
        assert!(none.is_empty());
    }

    #[test]
    fn a_raised_top_works_on_its_bottom_and_five_working_faces() {
        let b = block();
        let top = face_of(&b, FaceRole::PlusZ);
        let r = region(&b, &BTreeSet::from([top]));
        let bx = Box3::new(Point3::new(-0.2, -0.2, -0.2), Point3::new(1.2, 0.8, 0.8));
        let ws: BTreeMap<FaceId, Working> = r
            .faces
            .iter()
            .map(|&f| {
                (
                    f,
                    working(&b, f, None, b.faces[f].sense, true, &bx).unwrap(),
                )
            })
            .collect();
        // unmetered: a unit test.
        let w = work_body(K, &b, &r, &ws, &crate::work::Meter::free()).unwrap();
        assert_eq!(w.body.kind(), crate::topo::BodyKind::Sheet);
        assert!(crate::check::check_topology(&w.body).is_empty());
        assert_eq!(w.body.faces().count(), 6);
        assert_eq!(w.working.len(), 5);
        // Every face keeps its original's name.
        for f in w.body.faces() {
            let n = w.body.faces[f].name;
            assert_eq!(w.body.faces[f].name, b.faces[w.origin[&f]].name, "{n}");
        }
        assert_eq!(w.frontier.len(), 4);
        // Five rectangles' sides.
        assert_eq!(w.clipped.len(), 20);
    }
    #[test]
    fn working_faces_meet_each_other_and_their_frontier_neighbours() {
        let b = block();
        let top = face_of(&b, FaceRole::PlusZ);
        let r = region(&b, &BTreeSet::from([top]));
        let bx = Box3::new(Point3::new(-0.2, -0.2, -0.2), Point3::new(1.2, 0.8, 0.8));
        let ws: BTreeMap<FaceId, Working> = r
            .faces
            .iter()
            .map(|&f| {
                (
                    f,
                    working(&b, f, None, b.faces[f].sense, true, &bx).unwrap(),
                )
            })
            .collect();
        // unmetered: a unit test.
        let w = work_body(K, &b, &r, &ws, &crate::work::Meter::free()).unwrap();
        let pairs = w.pairs();
        let bottom = *w
            .origin
            .iter()
            .find(|(_, o)| **o == face_of(&b, FaceRole::MinusZ))
            .unwrap()
            .0;
        // Each side with the bottom, across its frontier edge.
        assert_eq!(
            pairs
                .iter()
                .filter(|&&(a, c)| a == bottom || c == bottom)
                .count(),
            4
        );
        // The top with each side, and each side with its two neighbours;
        // opposite sides' boxes are flat slabs apart: 8 pairs.
        let working_pairs = pairs
            .iter()
            .filter(|&&(a, c)| w.working.contains(&a) && w.working.contains(&c))
            .count();
        assert_eq!(working_pairs, 8);
        for &(a, c) in &pairs {
            assert!(a < c);
        }
    }

    /// #1836: a face's parameter spans covered by their hull, or round a
    /// period by the least arc holding them, across the seam too; none
    /// that turns half way round.
    #[test]
    fn spans_are_covered_by_the_least_arc_round_a_period() {
        use core::f64::consts::TAU;
        assert_eq!(cover(&[[0.5, 1.0], [-2.0, 0.0]], None), Some([-2.0, 1.0]));
        assert_eq!(
            cover(&[[0.5, 1.0], [0.25, 0.75]], Some(TAU)),
            Some([0.25, 1.0])
        );
        // Fins either side of the seam: one arc from 6.1 past 2π.
        let [a, b] = cover(&[[6.1, TAU], [0.0, 0.1]], Some(TAU)).unwrap();
        assert!(
            (a - 6.1).abs() < 1e-12 && (b - (TAU + 0.1)).abs() < 1e-12,
            "{a} {b}"
        );
        // Spans a period apart are one span.
        assert_eq!(
            cover(&[[0.5, 1.0], [0.5 + TAU, 1.0 + TAU]], Some(TAU)),
            Some([0.5, 1.0])
        );
        assert_eq!(cover(&[[0.0, 1.0], [3.0, 4.0]], Some(TAU)), None);
        assert_eq!(cover(&[[0.0, 3.2]], Some(TAU)), None);
        assert_eq!(cover(&[], None), None);
        assert_eq!(cover(&[[0.0, f64::INFINITY]], None), None);
    }

    #[test]
    fn a_wall_a_hair_outside_a_cylinders_box_is_met() {
        // A cylinder of radius 3 mm and a plane 1e-15 m beyond its side,
        // tangent within the resolution: their boxes are apart, grown by
        // their tolerances they meet (NIST FTC 08's pocket corner, #653).
        use crate::geom::{Frame, Plane, Surface, Vector3};
        let r = 0.003;
        let (c, _) = crate::primitive::cylinder(K, r, 0.01, &crate::geom::Rigid::IDENTITY).unwrap();
        let side = c
            .faces()
            .find(|&f| matches!(c.surfaces[c.faces[f].surface], Surface::Cylinder(_)))
            .unwrap();
        let frame = Frame::new(
            Point3::new(0.0, -(r + 1e-15), 0.0),
            Vector3::new(0.0, -1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap();
        let wall = Surface::Plane(Plane::new(frame));
        let (s, _) = crate::sheet::from_surface(K, &wall, [[-0.01, 0.01], [-0.01, 0.01]]).unwrap();
        let w = s.faces().next().unwrap();
        assert!(
            !crate::intersect::face_box(&c, side).intersects(&crate::intersect::face_box(&s, w))
        );
        assert!(grown_box(&c, side).intersects(&grown_box(&s, w)));
    }

    /// Plan 21.A: the rounded block's low ball deleted over rung 2's
    /// region. Each pin is its input face copied, with no clipped side;
    /// no two pins are paired; each pin is paired with every working
    /// face whose box meets its box.
    #[test]
    fn pinned_faces_are_copied_whole_and_met_only_by_working_faces() {
        let (b, low, _) = super::super::near::tests::rounded();
        let ring = region(&b, &BTreeSet::from([low])).grown(&b);
        let still = |f: FaceId| ring.faces.contains(&f) && f != low;
        let pins = super::super::near::pinned(&b, &ring, &still, &BTreeSet::new());
        assert!(!pins.is_empty());
        let rest = ring.without(&b, &pins);
        let bx = region_box(&b, &ring, 0.1);
        let ws: BTreeMap<FaceId, Working> = rest
            .faces
            .iter()
            .filter(|&&f| f != low)
            .map(|&f| {
                (
                    f,
                    working(&b, f, None, b.faces[f].sense, true, &bx).unwrap(),
                )
            })
            .collect();
        // unmetered: a unit test.
        let w = work_body(K, &b, &rest, &ws, &crate::work::Meter::free())
            .unwrap()
            .pinning(&pins);
        assert_eq!(w.pinned.len(), pins.len());
        for &p in &w.pinned {
            assert!(!w.working.contains(&p));
            assert!(pins.contains(&w.origin[&p]));
            assert_eq!(w.body.faces[p].name, b.faces[w.origin[&p]].name);
            for fin in w.body.face_loops(p).flat_map(|l| w.body.loop_fins(l)) {
                assert!(!w.clipped.contains(&w.body.fins[fin].edge));
            }
        }
        let pairs = w.pairs();
        for &(x, y) in &pairs {
            assert!(
                !(w.pinned.contains(&x) && w.pinned.contains(&y)),
                "two pins paired: {x:?} {y:?}"
            );
        }
        let mut met = 0;
        for &p in &w.pinned {
            for &a in &w.working {
                if grown_box(&w.body, p).intersects(&grown_box(&w.body, a)) {
                    assert!(pairs.contains(&(p.min(a), p.max(a))), "{p:?} {a:?}");
                    met += 1;
                }
            }
        }
        assert!(met > 0);
        // Unpinned, the same working body has no pins.
        // unmetered: a unit test.
        let plain = work_body(K, &b, &rest, &ws, &crate::work::Meter::free()).unwrap();
        assert!(plain.pinned.is_empty());
    }
}
