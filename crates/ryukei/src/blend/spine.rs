//! Spines: where the centre of a fillet's ball runs.
//!
//! A ball of radius `r` touching both faces of an edge has its centre on
//! both faces' offsets by `r` towards the material (inside the body at a
//! convex edge, outside at a concave one). Offsets keep their surfaces'
//! parameters, so the spine's pcurve on each offset is also where the
//! ball touches that face: the rail. The spine is one branch of the
//! offsets' intersection, the one through the centre of the ball that
//! touches both faces in the plane normal to the edge at its middle,
//! turned to run the way the edge does.

use super::convex::{Bend, BendFail, bend};
use super::spec::Spec;
use crate::geom::{Box3, Curve, Curve2, Point3, Surface, Vector3};
use crate::intersect::{self, Failure, SurfaceHit};
use crate::tol::LINEAR_RESOLUTION;
use crate::topo::{Body, FaceId, Sense};
use crate::{BlendError, Error};

/// A fillet's spine.
#[derive(Clone, Debug)]
pub(crate) struct Spine {
    /// The ball's centres, running the way the edge does over `range`.
    pub(crate) curve: Curve,
    pub(crate) range: [f64; 2],
    /// The spine on the offset of each of the edge's faces, in the order
    /// of [`Spec::faces`]: a pcurve and the affine map from the spine's
    /// parameter to its own. The offsets keep their faces' parameters, so
    /// these are the rails' pcurves on the faces.
    pub(crate) pcurves: [(Curve2, [f64; 2]); 2],
    /// How far the spine and its pcurves' images may stray from the
    /// offsets.
    pub(crate) tolerance: f64,
    /// The faces the spine was made from, and their offsets.
    pub(crate) faces: [FaceId; 2],
    pub(crate) offsets: [Surface; 2],
    /// The faces' surfaces the offsets stand on: a spline's or swept
    /// surface's carried past its domain where the face reaches its edge
    /// ([`room`]), so rails and pipes run on past the face's ends; the
    /// rest as they are.
    pub(crate) supports: [Surface; 2],
    pub(crate) convex: bool,
    pub(crate) radius: f64,
    /// The spine's parameter at the ball that touches the edge's middle.
    pub(crate) mid: f64,
}

/// The spine of a fillet of `radius` on the resolved edge. Fails with
/// `SmoothEdge`, `ConvexityChanges` or `Uncertain` where the edge's bend
/// can't be given, `RadiusTooLarge` where an offset collapses or no
/// branch passes the ball at the edge's middle, `Unsupported` where the
/// offsets can't be intersected, and `Uncertain` where their
/// intersection isn't certified.
pub(crate) fn spine(
    body: &Body,
    spec: &Spec,
    radius: f64,
    meter: &crate::work::Meter,
) -> Result<Spine, Error> {
    let at = spec.name;
    let convex = match bend(body, spec.edge) {
        Ok(Bend::Convex) => true,
        Ok(Bend::Concave) => false,
        Ok(Bend::Smooth) => return Err(BlendError::SmoothEdge { edge: at }.into()),
        Err(BendFail::Changes) => return Err(BlendError::ConvexityChanges { edge: at }.into()),
        Err(BendFail::Uncertain) => return Err(BlendError::Uncertain { at }.into()),
    };
    let too_large = || -> Error { BlendError::RadiusTooLarge { edge: at }.into() };
    let mut offsets = Vec::with_capacity(2);
    let mut supports = Vec::with_capacity(2);
    for (i, &face) in spec.faces.iter().enumerate() {
        let f = &body.faces[face];
        let own = &body.surfaces[f.surface];
        let flat = twin(own);
        let s = flat.as_ref().unwrap_or(own);
        // Towards the material: against the outward normal at a convex
        // edge, along it at a concave one.
        let outward = if f.sense == Sense::Forward { 1.0 } else { -1.0 };
        let d = if convex { -radius } else { radius } * outward;
        // A spline's or swept surface's offset over about the face's own
        // box: the ball touches the face only there, and the whole surface
        // may fold where the face doesn't reach.
        let rect = intersect::face_rect(body, face);
        let (support, domain) = room(s, rect, ROOM[i]);
        let off = match support.offset_within(d, domain) {
            Some(Ok(o)) => (o, support),
            Some(Err(_)) if &support != s => {
                // Carried on, it folded; the face's own box alone may not.
                let rect = rect.unwrap_or(s.domain());
                let o = s
                    .offset_within(d, rect)
                    .ok_or(BlendError::Unsupported { at: f.name })?
                    .map_err(|_| too_large())?;
                (o, s.clone())
            }
            Some(Err(_)) => return Err(too_large()),
            None => return Err(BlendError::Unsupported { at: f.name }.into()),
        };
        offsets.push(off.0);
        supports.push(off.1);
    }
    let offsets: [Surface; 2] = [offsets[0].clone(), offsets[1].clone()];
    let supports: [Surface; 2] = [supports[0].clone(), supports[1].clone()];
    let centre = mid_centre(body, spec, &offsets, radius, convex).ok_or_else(too_large)?;
    let region = region(body, spec, radius);
    let hit = super::meet(&offsets[0], &offsets[1], &region, meter);
    let branches = match hit {
        Ok(SurfaceHit::Meet { branches, .. }) => branches,
        Ok(SurfaceHit::Coincident { .. }) => return Err(BlendError::Unsupported { at }.into()),
        Err(Failure::Unsupported) => return Err(BlendError::Unsupported { at }.into()),
        Err(Failure::Uncertain) => return Err(BlendError::Uncertain { at }.into()),
    };
    // The branch through the ball's centre: within ten of its tolerances.
    let mut best: Option<(f64, usize, f64)> = None;
    let mut near = 0;
    for (k, b) in branches.iter().enumerate() {
        let (t, d) = nearest(&b.curve, b.range, centre);
        if d <= 10.0 * b.tolerance.max(LINEAR_RESOLUTION) {
            near += 1;
            if best.is_none_or(|x| d < x.0) {
                best = Some((d, k, t));
            }
        }
    }
    let Some((_, k, mid)) = best else {
        return Err(too_large());
    };
    if near > 1 {
        return Err(BlendError::Uncertain { at }.into());
    }
    let b = branches.into_iter().nth(k).expect("a chosen branch");
    // A closed branch fitted as a clamped spline starts opposite the ball
    // at the edge's middle, so the blend takes one stretch of it. Any
    // start about there will do, so it keeps clear of the spline's knots.
    let [r0, r1] = b.range;
    let b = crate::intersect::reseamed_clear(
        b,
        r0 + (mid - r0 + (r1 - r0) / 2.0).rem_euclid(r1 - r0),
        crate::geom::pipe::least_span(radius),
    );
    let mid = if mid < b.range[0] {
        mid + (r1 - r0)
    } else {
        mid
    };
    let e = &body.edges[spec.edge];
    let [t0, t1] = e.interval;
    let along = body.curves[e.curve].eval((t0 + t1) / 2.0).d1;
    let mut s = Spine {
        curve: b.curve,
        range: b.range,
        pcurves: b.pcurves,
        tolerance: b.tolerance.max(LINEAR_RESOLUTION),
        faces: spec.faces,
        offsets,
        supports,
        convex,
        radius,
        mid,
    };
    if s.curve.eval(mid).d1.dot(along) < 0.0 {
        s = s.reversed();
    }
    Ok(s)
}

impl Spine {
    /// The same spine run backwards.
    ///
    /// A periodic curve's `c` (a circle's or an ellipse's `0`) would put
    /// the range a period below the reversed curve's domain. Read over the
    /// curve's domain, as a fillet's pipe and band are, a clamped pcurve
    /// is then read past its ends (#2048): where a pcurve is clamped, the
    /// range, the middle and the maps move on by whole periods into the
    /// domain. Periodic and unbounded pcurves read alike either way and
    /// keep their maps.
    pub(crate) fn reversed(self) -> Self {
        let (curve, c) = self.curve.reversed();
        let range = [c - self.range[1], c - self.range[0]];
        let clamped = self
            .pcurves
            .iter()
            .any(|(pc, _)| pc.period().is_none() && pc.domain().iter().all(|x| x.is_finite()));
        let shift = match curve.period() {
            Some(p) if p > 0.0 && clamped => {
                let d0 = curve.domain()[0];
                let slack = 1e-9 * p;
                ((d0 - slack - range[0]) / p).ceil().max(0.0) * p
            }
            _ => 0.0,
        };
        // At `t + shift` the map reads where the unshifted one did at `t`.
        let flip = |(p, m): (Curve2, [f64; 2])| (p, [m[0] + m[1] * (c + shift), -m[1]]);
        let [a, b] = self.pcurves;
        Self {
            curve,
            range: [range[0] + shift, range[1] + shift],
            pcurves: [flip(a), flip(b)],
            mid: c - self.mid + shift,
            ..self
        }
    }

    /// The point where the ball centred at the spine's parameter `t`
    /// touches face `k` (in the order of [`Spec::faces`]), by the surface
    /// its offset stands on at the spine's pcurve on the offset.
    pub(crate) fn foot(&self, k: usize, t: f64) -> Point3 {
        let (c, m) = &self.pcurves[k];
        let uv = c.point(m[0] + m[1] * t);
        self.supports[k].point(uv.x, uv.y)
    }
}

/// Whether the ball touching both faces of another resolved edge at its
/// middle is on `spine`: true for edges joined tangentially between the
/// same two faces, whose offsets meet in the same branch.
pub(crate) fn ball_on(body: &Body, spec: &Spec, spine: &Spine) -> bool {
    let Some(offsets) = spine_faces(spine, spec) else {
        return false;
    };
    let Some(c) = mid_centre(body, spec, &offsets, spine.radius, spine.convex) else {
        return false;
    };
    let (_, d) = nearest(&spine.curve, spine.range, c);
    d <= 10.0 * spine.tolerance
}

/// The spine's offsets in the order of `spec`'s faces, when it has the
/// same two.
fn spine_faces(spine: &Spine, spec: &Spec) -> Option<[Surface; 2]> {
    let pick = |f: FaceId| {
        let k = spine.faces.iter().position(|&g| g == f)?;
        Some(spine.offsets[k].clone())
    };
    Some([pick(spec.faces[0])?, pick(spec.faces[1])?])
}

/// The parameter in `range` of the point of `curve` nearest `p`, and its
/// distance.
pub(crate) fn nearest(curve: &Curve, range: [f64; 2], p: Point3) -> (f64, f64) {
    let t = curve.project(p).param;
    let t = match curve.period() {
        Some(period) if !(range[0]..=range[1]).contains(&t) => {
            let k = ((range[0] - t) / period).ceil();
            t + k * period
        }
        _ => t,
    }
    .clamp(range[0], range[1]);
    (t, curve.point(t).distance(p))
}

/// The surfaces of a resolved edge's faces, in its order, as blends work
/// on them: each carried past its domain about the face as [`room`]
/// carries it.
pub(crate) fn supports(body: &Body, spec: &Spec) -> [Surface; 2] {
    [0, 1].map(|i| {
        let face = spec.faces[i];
        let own = &body.surfaces[body.faces[face].surface];
        match twin(own) {
            Some(plane) => plane,
            None => room(own, intersect::face_rect(body, face), ROOM[i]).0,
        }
    })
}

/// The plane a flat NURBS lies in (every control point within half the
/// resolution of it, [`intersect::coincide::planar`]), its normal along the
/// spline's natural normal: blends work on it, so their spines, rails and
/// surfaces between flat splines are lines, cylinders and tori, and their
/// rails' pcurves are found on the spline itself after
/// ([`super::rail::onto`]).
pub(crate) fn twin(s: &Surface) -> Option<Surface> {
    let Surface::Nurbs(n) = s else {
        return None;
    };
    let plane = intersect::coincide::planar(n)?;
    let f = *plane.frame()?;
    let [du, dv] = n.domain();
    let mid = n.normal((du[0] + du[1]) / 2.0, (dv[0] + dv[1]) / 2.0)?;
    if mid.get().dot(f.z().get()) > 0.0 {
        Some(plane)
    } else {
        let flipped = crate::geom::Frame::new(f.origin(), -f.z().get(), f.x().get()).ok()?;
        Some(Surface::Plane(crate::geom::Plane::new(flipped)))
    }
}

/// How much of its width each of an edge's faces grows by ([`room`]).
const ROOM: [f64; 2] = [0.25, 0.3];

/// The surface a face's offset stands on and the box of its parameters
/// it is over. An analytic surface or a pipe stands as it is. A spline's
/// or swept surface's box is the face's (`rect`) grown by `part` of its
/// width each way along every bounded direction, the surface carried
/// exactly past its domain where that reaches beyond it
/// ([`intersect::carried_by`], the margins past the domain halved up to
/// four times where a rational spline can't be carried so far): a face
/// often fills its surface's domain,
/// and a spine ending on its edge would end the blend exactly on the face
/// cutting it off, where no crossing can be found. The two faces grow by
/// different parts ([`ROOM`]), so their offsets' boxes don't end
/// together either.
pub(crate) fn room(
    s: &Surface,
    rect: Option<[[f64; 2]; 2]>,
    part: f64,
) -> (Surface, [[f64; 2]; 2]) {
    let domain = s.domain();
    let Some(rect) = rect else {
        return (s.clone(), domain);
    };
    if s.frame().is_some() || matches!(s, Surface::Pipe(_)) {
        return (s.clone(), rect);
    }
    let (pu, pv) = s.periods();
    let periods = [pu, pv];
    let mut grown = rect;
    let mut past = [[0.0; 2]; 2];
    for k in 0..2 {
        if periods[k].is_some() {
            continue;
        }
        let m = part * (rect[k][1] - rect[k][0]);
        grown[k] = [rect[k][0] - m, rect[k][1] + m];
        past[k] = [
            (domain[k][0] - grown[k][0]).max(0.0),
            (grown[k][1] - domain[k][1]).max(0.0),
        ];
    }
    // Carried too far, a rational spline's weights can reach zero
    // (`extended` refuses): halve the margins up to four times.
    for _ in 0..5 {
        if past.iter().flatten().all(|&m| m == 0.0) {
            break;
        }
        if let Some(c) = intersect::carried_by(s, past) {
            return (c, grown);
        }
        for k in 0..2 {
            for side in 0..2 {
                if past[k][side] > 0.0 {
                    past[k][side] /= 2.0;
                    let edge = domain[k][side];
                    grown[k][side] = if side == 0 {
                        edge - past[k][side]
                    } else {
                        edge + past[k][side]
                    };
                }
            }
        }
    }
    (s.clone(), grown)
}

/// Where the offsets are intersected: both faces' boxes, grown by twice
/// the radius, which holds every ball touching both faces.
fn region(body: &Body, spec: &Spec, radius: f64) -> Box3 {
    let [a, b] = spec.faces.map(|f| intersect::face_box(body, f));
    a.union(&b).grow(2.0 * radius)
}

/// The centre of the ball of `radius` that touches both faces in the plane
/// normal to the edge at its middle: Newton's method on both offsets and
/// that plane, from the centre two flat faces with the edge's normals
/// would give. `None` if it does not settle.
fn mid_centre(
    body: &Body,
    spec: &Spec,
    offsets: &[Surface; 2],
    radius: f64,
    convex: bool,
) -> Option<Point3> {
    let e = &body.edges[spec.edge];
    let [t0, t1] = e.interval;
    let tm = (t0 + t1) / 2.0;
    let ev = body.curves[e.curve].eval(tm);
    let (p, along) = (ev.point, ev.d1.normalize()?.get());
    let normal = |k: usize| -> Option<Vector3> {
        let face = &body.faces[spec.faces[k]];
        let uv = body.fin_uv(spec.fins[k], tm)?;
        let n = body.surfaces[face.surface].normal(uv.x, uv.y)?.get();
        Some(if face.sense == Sense::Forward { n } else { -n })
    };
    let (na, nb) = (normal(0)?, normal(1)?);
    let toward = if convex { -1.0 } else { 1.0 };
    let mut c = p + (na + nb) * (toward * radius / (1.0 + na.dot(nb)).max(1e-3));
    let scale = radius.max(p.to_vector().length()).max(1.0);
    for _ in 0..50 {
        // Each offset's tangent plane at the foot of c, and the edge's
        // normal plane at p.
        let mut rows = [Vector3::ZERO; 3];
        let mut rhs = [0.0; 3];
        for (k, off) in offsets.iter().enumerate() {
            let q = off.project(c);
            let (u, v) = q.param;
            let m = off.normal(u, v)?.get();
            rows[k] = m;
            rhs[k] = m.dot(q.point.to_vector());
        }
        rows[2] = along;
        rhs[2] = along.dot(p.to_vector());
        let next = solve3(rows, rhs)?;
        let step = next.distance(c);
        c = next;
        if step <= 1e-15 * scale {
            break;
        }
    }
    let ok = offsets.iter().all(|o| o.distance(c) <= LINEAR_RESOLUTION);
    ok.then_some(c)
}

/// The point `x` with `rows[k] · x = rhs[k]`, by Cramer's rule; `None`
/// when the rows are nearly dependent.
pub(crate) fn solve3(rows: [Vector3; 3], rhs: [f64; 3]) -> Option<Point3> {
    let [a, b, c] = rows;
    let det = a.dot(b.cross(c));
    if det.abs() <= 1e-12 {
        return None;
    }
    let x = (b.cross(c) * rhs[0] + c.cross(a) * rhs[1] + a.cross(b) * rhs[2]) / det;
    Some(Point3::ORIGIN + x)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blend::spec::resolve;
    use crate::blend::tests::{block, edge_of, slot};
    use crate::blend::{BlendKind, EdgeBlend};
    use crate::geom::Rigid;
    use crate::name::{FaceRole, Name, OpKey};

    fn spine_of(b: &Body, edge: Name, r: f64) -> Result<Spine, Error> {
        let specs = resolve(
            b,
            &[EdgeBlend {
                edge,
                kind: BlendKind::Fillet { radius: r },
            }],
        )?;
        // unmetered: a test
        spine(b, &specs[0], r, &crate::work::Meter::free())
    }

    /// The spine's distance from both offsets at a few parameters.
    fn on_offsets(s: &Spine) {
        for i in 0..=8 {
            let t = s.range[0] + (s.range[1] - s.range[0]) * i as f64 / 8.0;
            let p = s.curve.point(t);
            for o in &s.offsets {
                assert!(o.distance(p) <= s.tolerance + 1e-12, "{}", o.distance(p));
            }
        }
    }

    #[test]
    fn a_box_edges_spine_is_a_line_inside() {
        let b = block();
        let e = edge_of(&b, FaceRole::PlusX, FaceRole::PlusZ);
        let s = spine_of(&b, e, 0.2).unwrap();
        assert!(s.convex);
        let Curve::Line(_) = s.curve else {
            panic!("{:?}", s.curve)
        };
        let c = s.curve.point(s.mid);
        assert!((c.x - 0.8).abs() < 1e-12 && (c.z - 0.8).abs() < 1e-12);
        assert!((c.y - 0.5).abs() < 1e-12);
        on_offsets(&s);
        // It runs the way the edge does.
        let n = crate::blend::tests::edge_id(&b, e);
        let ed = b.edge(n).unwrap();
        let d = b.curve(ed.curve).unwrap().eval(ed.interval[0]).d1;
        assert!(s.curve.eval(s.mid).d1.dot(d) > 0.0);
        // The feet are on the faces, a radius from the centre.
        for k in 0..2 {
            let f = s.foot(k, s.mid);
            assert!((f.distance(c) - 0.2).abs() < 1e-12);
        }
    }

    #[test]
    fn a_rims_spine_is_a_circle_and_a_concave_foots_is_outside() {
        let (cyl, _) = crate::primitive::cylinder(OpKey(1), 1.0, 1.0, &Rigid::IDENTITY).unwrap();
        let rim = cyl.edges().next().unwrap();
        let s = spine_of(&cyl, cyl.edge(rim).unwrap().name, 0.25).unwrap();
        let Curve::Circle(c) = &s.curve else {
            panic!("{:?}", s.curve)
        };
        assert!((c.radius() - 0.75).abs() < 1e-12);
        on_offsets(&s);
        let u = crate::blend::tests::boss();
        let foot = u
            .edges()
            .find(|&e| bend(&u, e) == Ok(Bend::Concave))
            .unwrap();
        let s = spine_of(&u, u.edge(foot).unwrap().name, 0.1).unwrap();
        assert!(!s.convex);
        let Curve::Circle(c) = &s.curve else {
            panic!("{:?}", s.curve)
        };
        // The boss has radius 1 and stands on the plate at z = 1.
        assert!((c.radius() - 1.1).abs() < 1e-12);
        assert!((c.frame().origin().z - 1.1).abs() < 1e-12);
    }

    #[test]
    fn a_slots_arc_spine_is_a_circle_and_its_line_spine_a_line() {
        let b = slot();
        let mut lines = 0;
        let mut circles = 0;
        for e in b.edges() {
            if bend(&b, e) != Ok(Bend::Convex) {
                continue;
            }
            let s = spine_of(&b, b.edge(e).unwrap().name, 0.1).unwrap();
            on_offsets(&s);
            match s.curve {
                Curve::Line(_) => lines += 1,
                Curve::Circle(_) => circles += 1,
                _ => panic!(),
            }
        }
        assert_eq!((lines, circles), (4, 4));
    }

    #[test]
    fn an_oblique_rims_spine_is_an_ellipse() {
        let b = crate::blend::tests::slanted();
        let rim = b
            .edges()
            .find(|&e| matches!(b.curve(b.edge(e).unwrap().curve), Some(Curve::Ellipse(_))))
            .unwrap();
        let s = spine_of(&b, b.edge(rim).unwrap().name, 0.2).unwrap();
        assert!(s.convex);
        assert!(matches!(s.curve, Curve::Ellipse(_)), "{:?}", s.curve);
        on_offsets(&s);
    }

    #[test]
    fn a_boss_on_a_shafts_spine_is_traced() {
        let b = crate::blend::tests::shaft();
        let foot = b
            .edges()
            .find(|&e| bend(&b, e) == Ok(Bend::Concave))
            .unwrap();
        let s = spine_of(&b, b.edge(foot).unwrap().name, 0.1).unwrap();
        assert!(!s.convex);
        assert!(matches!(s.curve, Curve::Nurbs(_)), "{:?}", s.curve);
        assert!(s.curve.is_closed());
        on_offsets(&s);
    }

    #[test]
    fn refusals() {
        let b = block();
        let e = edge_of(&b, FaceRole::PlusX, FaceRole::PlusZ);
        // The faces are a unit apart: a ball of radius 2 still fits
        // between the offsets' intersection, which is a line far inside.
        assert!(spine_of(&b, e, 2.0).is_ok());
        let (cyl, _) = crate::primitive::cylinder(OpKey(1), 1.0, 1.0, &Rigid::IDENTITY).unwrap();
        let rim = cyl.edges().next().unwrap();
        // A ball bigger than the cylinder: the offset collapses.
        assert_eq!(
            spine_of(&cyl, cyl.edge(rim).unwrap().name, 1.5).unwrap_err(),
            BlendError::RadiusTooLarge {
                edge: cyl.edge(rim).unwrap().name
            }
            .into()
        );
        let s = slot();
        let lateral = s
            .edges()
            .find(|&x| bend(&s, x) == Ok(Bend::Smooth))
            .unwrap();
        let n = s.edge(lateral).unwrap().name;
        assert_eq!(
            spine_of(&s, n, 0.1).unwrap_err(),
            BlendError::SmoothEdge { edge: n }.into()
        );
    }
    /// #2048: a closed spine run backwards keeps its feet where they
    /// were, read anywhere over its curve's domain, as a fillet's pipe and
    /// band read them. NIST FTC 07's ellipse spine was reversed to [-2π, 0]
    /// while its curve stayed on [0, 2π], and its feet were read off a
    /// clamped pcurve three radii away. Here a cylinder's rims, whose
    /// spines are circles, get clamped pcurves fitted on their offsets,
    /// as FTC 07's spline faces have; the elliptic prism's rims (spline
    /// spines) are checked as built.
    #[test]
    fn reversed_closed_spines_keep_their_feet() {
        let (cyl, _) = crate::primitive::cylinder(OpKey(1), 1.0, 1.0, &Rigid::IDENTITY).unwrap();
        let ell = crate::blend::tests::elliptic();
        let (mut seen, mut clamps) = (0, 0);
        for (b, r) in [(&cyl, 0.25), (&ell, 0.3)] {
            for e in b.edges() {
                let x = b.edge(e).unwrap();
                if !b.curve(x.curve).unwrap().is_closed() {
                    continue;
                }
                let Ok(mut s) = spine_of(b, x.name, r) else {
                    continue;
                };
                if let Some(period) = s.curve.period() {
                    // As `spine` makes it with clamped pcurves: the range
                    // on the curve's domain.
                    let [d0, _] = s.curve.domain();
                    let shift = ((d0 - s.range[0]) / period).round() * period;
                    s.range = s.range.map(|t| t + shift);
                    s.mid += shift;
                    // unmetered: a test
                    let free = crate::work::Meter::free();
                    for k in 0..2 {
                        let (fit, bound) =
                            intersect::fit_pcurve(&s.offsets[k], &s.curve, s.curve.domain(), &free)
                                .unwrap();
                        s.pcurves[k] = (Curve2::Nurbs2(std::sync::Arc::new(fit)), [0.0, 1.0]);
                        s.tolerance = s.tolerance.max(bound);
                    }
                }
                for s in [s.clone(), s.reversed()] {
                    let [d0, d1] = s.curve.domain();
                    let slack = 1e-9 * (d1 - d0);
                    if s.pcurves.iter().any(|(pc, _)| pc.period().is_none()) {
                        clamps += 1;
                        assert!(
                            s.range[0] >= d0 - slack && s.range[1] <= d1 + slack,
                            "{:?} outside {:?}",
                            s.range,
                            [d0, d1]
                        );
                    }
                    for i in 0..=256 {
                        let t = d0 + (d1 - d0) * f64::from(i) / 256.0;
                        let c = s.curve.point(t);
                        for k in 0..2 {
                            let off = (s.foot(k, t).distance(c) - r).abs();
                            assert!(off <= 10.0 * s.tolerance, "foot {k} at {t}: {off}");
                        }
                    }
                    seen += 1;
                }
            }
        }
        assert!(seen >= 6 && clamps >= 6, "{seen} {clamps}");
    }
}

#[cfg(test)]
mod splines {
    use super::*;
    use crate::blend::spec::resolve;
    use crate::blend::tests::{block, edge_of, spline_faces};
    use crate::blend::{BlendKind, EdgeBlend};
    use crate::name::FaceRole;

    /// A box whose faces are flat splines: blends work on their planes,
    /// so its spine is a line, and its feet are on the splines.
    #[test]
    fn flat_splines_give_exact_spines() {
        let b = spline_faces(block());
        let e = edge_of(&b, FaceRole::PlusX, FaceRole::PlusZ);
        let specs = resolve(
            &b,
            &[EdgeBlend {
                edge: e,
                kind: BlendKind::Fillet { radius: 0.2 },
            }],
        )
        .unwrap();
        // unmetered: a test
        let s = spine(&b, &specs[0], 0.2, &crate::work::Meter::free()).unwrap();
        assert!(matches!(s.curve, Curve::Line(_)), "{:?}", s.curve);
        for k in 0..2 {
            assert!(matches!(s.supports[k], Surface::Plane(_)));
            let face = &b.faces[specs[0].faces[k]];
            let own = &b.surfaces[face.surface];
            assert!(own.distance(s.foot(k, s.mid)) <= 1e-12);
        }
    }

    /// A curved spline face is carried past its domain: grown by a part
    /// of its box, carried exactly where that passes the domain's edge.
    #[test]
    fn curved_splines_are_carried_on() {
        use crate::geom::Plane;
        let n = crate::geom::offset::tests::wavy();
        assert_eq!(twin(&n), None);
        assert_eq!(n.domain(), [[0.0, 1.0], [0.0, 1.0]]);
        let near = |a: [[f64; 2]; 2], b: [[f64; 2]; 2]| {
            a.iter()
                .flatten()
                .zip(b.iter().flatten())
                .all(|(x, y)| (x - y).abs() < 1e-12)
        };
        // Inside its domain, nothing is carried.
        let (carried, grown) = room(&n, Some([[0.2, 0.8], [0.3, 0.7]]), 0.25);
        assert!(near(grown, [[0.05, 0.95], [0.2, 0.8]]), "{grown:?}");
        assert_eq!(carried, n);
        // Filling it, the spline is carried past its edges: a quarter of
        // a unit is too far for its weights, so by less.
        let (carried, grown) = room(&n, Some([[0.0, 1.0], [0.0, 1.0]]), 0.25);
        assert_ne!(carried, n);
        let [du, dv] = carried.domain();
        assert!(
            du[0] < 0.0 && du[1] > 1.0 && dv[0] < 0.0 && dv[1] > 1.0,
            "{du:?} {dv:?}"
        );
        assert!(near(grown, [du, dv]), "{grown:?}");
        // Exactly: the same points over the old domain.
        for (u, v) in [(0.1, 0.2), (0.7, 0.9)] {
            assert!(carried.point(u, v).distance(n.point(u, v)) <= 1e-13);
        }
        let plane = Surface::Plane(Plane::new(crate::geom::Frame::WORLD));
        let rect = [[0.2, 0.8], [0.3, 0.7]];
        assert_eq!(room(&plane, Some(rect), 0.25), (plane.clone(), rect));
    }
}
