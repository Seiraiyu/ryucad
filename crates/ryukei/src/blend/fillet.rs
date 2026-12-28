//! The surface a fillet lies on: the surface its ball sweeps along the
//! spine. Along a line it is a cylinder, along a circle a torus, both
//! with frames that keep the spine's parameter (and a cylinder's seam
//! opposite the middle of the section); along any other spine a
//! [`Pipe`] anchored on an analytic face, or on any face through its
//! rail's pcurve, so its `θ = 0` is the rail on that face. Where the
//! whole turn folds past the spine's curvature, the pipe is banded
//! between the feet (#1835). A closed fitted spine is made periodic
//! first, so a fillet all round a closed edge is a closed tube with no
//! seam edge.

use super::spine::Spine;
use crate::geom::jet::JVec;
use crate::geom::pipe::least_span;
use crate::geom::{
    Circle, Curve, Cylinder, Frame, NurbsCurve, Pipe, Point3, Revolution, Surface, Torus,
};
use crate::tol::LINEAR_RESOLUTION;
use crate::topo::Sense;
use std::sync::Arc;

/// Why a fillet surface could not be made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SurfaceFail {
    /// The ball is too big for the spine's curvature (a torus that would
    /// not be a ring, a pipe that would fold).
    TooLarge,
    /// A closed fitted spine that can't be made periodic.
    Unsupported,
    /// A spine whose pipe is certified but for spans too short for its
    /// rounding ([`least_span`]).
    ShortSpan,
}

/// The fillet surface of `spine` over its parameters `range`, anchored
/// on `anchor` (the surface of the edge's face `k` in the spine's order:
/// on its foot if it is analytic, else on the rail, the spine's pcurve on
/// its offset) where it is a pipe, and the sense of the fillet face on it: its natural
/// normal points away from the spine, out of the body at a convex edge.
/// `feet` are the points where the ball at the spine's middle touches the
/// two faces.
pub(crate) fn fillet_surface(
    spine: &Spine,
    (anchor, k): (&Surface, usize),
    range: [f64; 2],
    feet: [crate::geom::Point3; 2],
) -> Result<(Surface, Sense), SurfaceFail> {
    let pipe = |curve: Curve| {
        let made = |curve: Curve, folding: bool| {
            if anchor.frame().is_some() {
                if folding {
                    Pipe::new_folding(curve, spine.radius, anchor.clone())
                } else {
                    Pipe::new(curve, spine.radius, anchor.clone())
                }
            } else {
                let (pc, map) = &spine.pcurves[k];
                if folding {
                    Pipe::on_rail_folding(curve, spine.radius, anchor.clone(), pc.clone(), *map)
                } else {
                    Pipe::on_rail(curve, spine.radius, anchor.clone(), pc.clone(), *map)
                }
            }
        };
        let p = match made(curve.clone(), false) {
            Ok(p) => p,
            // Past half the edge's curvature radius the whole turn folds,
            // but the section between the feet may not: the pipe over the
            // band of θ the feet span, certified there (#1835). The
            // folding pipe is certified as the regular one but for `r κ <
            // 1`, so a spine refused for anything else is refused here
            // too and never banded (#2048).
            Err(_) => {
                let raw = made(curve.clone(), true).map_err(|_| SurfaceFail::TooLarge)?;
                let [d0, d1] = curve.domain();
                let params = (0..=64).map(|i| d0 + (d1 - d0) * f64::from(i) / 64.0);
                let band = raw
                    .band_spanned(params, |t| {
                        let c = spine.curve.point(t);
                        [spine.foot(0, t) - c, spine.foot(1, t) - c]
                    })
                    .ok_or(SurfaceFail::TooLarge)?;
                let banded = raw.banded(band).map_err(|_| SurfaceFail::TooLarge)?;
                // Only a pipe that carries the feet (the rails) is the
                // fillet: one displaced from them (#2048, NIST FTC 07's
                // spline chain) is refused, as before 34.A.
                // The 65 samples first, cheap, then certified over the whole
                // spine (ryukei 36.C): a pipe displaced only between the
                // samples is refused too.
                let params = (0..=64).map(|i| d0 + (d1 - d0) * f64::from(i) / 64.0);
                if !within_reach(feet_off(&banded, spine, params), spine.radius)
                    || !feet_carried(spine, [d0, d1])
                {
                    return Err(SurfaceFail::TooLarge);
                }
                banded
            }
        };
        Ok(Surface::Pipe(Arc::new(p)))
    };
    let sense = if spine.convex {
        Sense::Forward
    } else {
        Sense::Reversed
    };
    let r = spine.radius;
    let surface = match &spine.curve {
        Curve::Line(l) => {
            // The seam opposite the middle of the section.
            let c = spine.curve.point(spine.mid);
            let middle = (feet[0] - c) + (feet[1] - c);
            let frame = Frame::new(l.origin(), l.dir().get(), -middle)
                .map_err(|_| SurfaceFail::TooLarge)?;
            Surface::Cylinder(Cylinder::new(frame, r).map_err(|_| SurfaceFail::TooLarge)?)
        }
        // A ring torus where the spine circle is larger than the ball;
        // otherwise the band of the spindle (or horn) torus between the
        // feet (#1782).
        Curve::Circle(c) => match Torus::new(*c.frame(), c.radius(), r) {
            Ok(t) => Surface::Torus(t),
            Err(_) => band(c, r, feet)?,
        },
        Curve::Nurbs(n) => {
            let [d0, d1] = n.domain();
            let whole = range[0] <= d0 && range[1] >= d1;
            let least = least_span(r);
            let [a, b] = clear_ends(n, [range[0].max(d0), range[1].min(d1)], least);
            let curve = if whole && spine.curve.is_closed() {
                n.bezier_periodic().ok_or(SurfaceFail::Unsupported)?
            } else {
                n.part([a, b]).map_err(|_| SurfaceFail::Unsupported)?
            };
            pipe(Curve::Nurbs(Arc::new(curve))).map_err(|fail| {
                // Refused only for spans too short for the radius, the
                // radius isn't what is wrong (ryukei 38.B, #1952).
                // Nor is a span short that its feet, which don't slow as
                // the radius nears what they roll on, cross at length.
                let apart = long_runs(n, [a, b], |s| {
                    let feet = (0..2).map(|k| spine.foot(k, s[0]).distance(spine.foot(k, s[1])));
                    feet.fold(along(n, s), f64::max) < least
                });
                let builds = |&run: &[f64; 2]| {
                    n.part(run)
                        .is_ok_and(|c| pipe(Curve::Nurbs(Arc::new(c))).is_ok())
                };
                match apart {
                    Some(runs) if runs.iter().all(builds) => SurfaceFail::ShortSpan,
                    _ => fail,
                }
            })?
        }
        other => pipe(other.clone())?,
    };
    Ok((surface, sense))
}

/// The length along `n` between two of its parameters, by the speed
/// midway: enough to tell a sliver from a span.
fn along(n: &NurbsCurve, [a, b]: [f64; 2]) -> f64 {
    (b - a) * n.eval(0.5 * (a + b)).d1.length()
}

/// `range` with an end that lies less than `least` past an inner knot of
/// `n` moved in to that knot, so a cut there leaves no sliver (ryukei
/// 38.B, #1952). An open fillet's ends are free: its range runs a quarter
/// of the rails' span past them, and an end moves in by at most half of
/// that (a twelfth of the range), so the rails stay on the surface.
fn clear_ends(n: &NurbsCurve, [a, b]: [f64; 2], least: f64) -> [f64; 2] {
    let ks = n.knots().knots();
    let near = |s: [f64; 2]| s[1] - s[0] < (b - a) / 12.0 && along(n, s) < least;
    let lo = ks.iter().find(|&&k| k > a).filter(|&&k| near([a, k]));
    let hi = ks.iter().rfind(|&&k| k < b).filter(|&&k| near([k, b]));
    [lo.copied().unwrap_or(a), hi.copied().unwrap_or(b)]
}

/// The runs of `n`'s spans over `range` between those `short` says are:
/// `None` where none is, or all are.
fn long_runs(
    n: &NurbsCurve,
    [a, b]: [f64; 2],
    short: impl Fn([f64; 2]) -> bool,
) -> Option<Vec<[f64; 2]>> {
    let mut at = vec![a];
    at.extend(n.knots().knots().iter().filter(|&&k| a < k && k < b));
    at.push(b);
    let mut runs: Vec<[f64; 2]> = Vec::new();
    let mut any = false;
    for w in at.windows(2) {
        if short([w[0], w[1]]) {
            any = true;
        } else {
            match runs.last_mut() {
                Some(r) if r[1] == w[0] => r[1] = w[1],
                _ => runs.push([w[0], w[1]]),
            }
        }
    }
    (any && !runs.is_empty()).then_some(runs)
}

/// The band a ball of radius `r` sweeps along the circle `c` where `c`
/// is no larger than the ball (a spindle or horn torus, which
/// [`Torus::new`] refuses): the section's arc between the feet, the
/// shorter way, turned about `c`'s axis, a [`Revolution`] in `c`'s frame
/// so its `u` is the spine's parameter. Its natural normal points away
/// from the spine, as a torus's does. `TooLarge` where the arc comes
/// within `100 × LINEAR_RESOLUTION` of the axis: ρ = ρ_s + r cos φ is
/// least at an end of the arc, or at φ = π where the arc passes it.
fn band(c: &Circle, r: f64, feet: [Point3; 2]) -> Result<Surface, SurfaceFail> {
    use core::f64::consts::{PI, TAU};
    let f = c.frame();
    let rho = c.radius();
    let (x, z) = (f.x().get(), f.z().get());
    // A foot's angle about the section's centre, in its meridian plane.
    let angle = |p: Point3| {
        let q = f.to_local(p);
        crate::math::atan2(q.z, crate::math::hypot(q.x, q.y) - rho)
    };
    let a = angle(feet[0]);
    let to = a + (angle(feet[1]) - a + PI).rem_euclid(TAU) - PI;
    let (lo, hi) = (a.min(to), a.max(to));
    let passes_pi = (lo..=hi).contains(&PI) || (lo..=hi).contains(&-PI);
    let least = if passes_pi {
        rho - r
    } else {
        rho + r * crate::math::cos(lo).min(crate::math::cos(hi))
    };
    if least <= 100.0 * LINEAR_RESOLUTION {
        return Err(SurfaceFail::TooLarge);
    }
    // The section circle in the frame's xz half-plane, counterclockwise
    // from x to z, its start (the NURBS's seam) opposite the arc's middle.
    let mid = 0.5 * (lo + hi);
    let seam = -(x * crate::math::cos(mid) + z * crate::math::sin(mid));
    let frame =
        Frame::new(f.origin() + x * rho, -f.y().get(), seam).map_err(|_| SurfaceFail::TooLarge)?;
    let (n, _) = Circle::new(frame, r)
        .and_then(|s| s.to_nurbs())
        .map_err(|_| SurfaceFail::TooLarge)?;
    let at = |phi: f64| {
        f.origin() + x * (rho + r * crate::math::cos(phi)) + z * (r * crate::math::sin(phi))
    };
    let (s0, s1) = (n.project(at(lo)).param, n.project(at(hi)).param);
    let arc = n
        .part([s0.min(s1), s0.max(s1)])
        .map_err(|_| SurfaceFail::TooLarge)?;
    Revolution::new(*f, Curve::Nurbs(Arc::new(arc)))
        .map(|s| Surface::Revolution(Arc::new(s)))
        .map_err(|_| SurfaceFail::TooLarge)
}

/// How far, as a fraction of the radius, a banded pipe's feet may lie
/// from it (#2048). #1835's banded fillets carry theirs to under 2e-4
/// of the radius (1.5e-7 m at 1 mm, the pedestal's); the displaced pipe
/// of #2048 missed by 3.4 radii.
const FEET_REACH: f64 = 1e-3;

/// The farthest a fillet's feet lie from `pipe` at `params` of its
/// spine: each foot against the pipe's point at the foot's own angle
/// about the spine. `None` where the pipe's frame isn't defined or a
/// distance is NaN.
fn feet_off(pipe: &Pipe, spine: &Spine, params: impl IntoIterator<Item = f64>) -> Option<f64> {
    let mut far = 0.0f64;
    for t in params {
        let e1 = pipe.normal(t, 0.0)?.get();
        let e2 = pipe.normal(t, core::f64::consts::FRAC_PI_2)?.get();
        let c = spine.curve.point(t);
        for k in 0..2 {
            let foot = spine.foot(k, t);
            let w = foot - c;
            let th = crate::math::atan2(w.dot(e2), w.dot(e1));
            let d = pipe.point(t, th).distance(foot);
            // `max` would drop a NaN; it is a foot not carried.
            if d.is_nan() {
                return None;
            }
            far = far.max(d);
        }
    }
    Some(far)
}

/// The most cells [`feet_carried`] visits, over the whole spine.
const FEET_CELLS: usize = 1 << 14;

/// Whether every foot of `spine` over `[d0, d1]` of its parameter is
/// certified within [`FEET_REACH`] of the circle of its radius about the
/// spine at that parameter, in the plane normal to the spine: the circle
/// any pipe about the spine has there, so the banded pipe carries it
/// (ryukei 36.C, #2048). Whether the foot's angle stays in the band is
/// the rails' to show: a rail that leaves it fails its pcurve's fit.
///
/// A clamped pcurve read past its ends (#2048's fault) is refused
/// outright. Otherwise, over cells of the parameter, halved up to 12
/// times, with `w = foot − c` and `δ` the offset from a cell's middle `m`:
/// `q₁ = |w|² − r²` and `q₂ = w · c'` are enclosed by their mean value
/// forms, `q(m) + q'(cell) δ`, sound across a spline's knots (the
/// derivatives' enclosures hull both sides) and as tight as `δ²` where
/// both vanish (the feet on the circle, `q'` too). The foot is `|q₂|/|c'|`
/// from the circle's plane and `|ρ − r| ≤ (|q₁| + along²)/r` from the
/// circle within it. A cell undecided at the deepest, or past
/// [`FEET_CELLS`], refuses. Its work is held by that fixed cap, as a
/// pipe's certification is by `THETA_CELLS`, so it takes no meter: the
/// same cells on every machine, whatever the budget.
fn feet_carried(spine: &Spine, [d0, d1]: [f64; 2]) -> bool {
    use crate::geom::pipe::Foot;
    use crate::interval::Interval;
    type V = [Interval; 3];
    let dot = |a: V, b: V| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let sub = |a: V, b: V| -> V { core::array::from_fn(|k| a[k] - b[k]) };
    let two = Interval::point(2.0);
    let r = spine.radius;
    let reach = FEET_REACH * r;
    let mut feet = Vec::with_capacity(2);
    for (k, (pc, map)) in spine.pcurves.iter().enumerate() {
        if pc.period().is_none() {
            let [p0, p1] = pc.domain();
            if p0.is_finite() && p1.is_finite() {
                let (a, b) = (map[0] + map[1] * d0, map[0] + map[1] * d1);
                let slack = 1e-9 * (p1 - p0);
                if a.min(b) < p0 - slack || a.max(b) > p1 + slack {
                    return false;
                }
            }
        }
        let Some(foot) = Foot::new(pc, *map) else {
            return false;
        };
        feet.push((foot, &spine.supports[k]));
    }
    // Whether the feet over `[a, b]` are carried: `None` where rounding
    // can't tell.
    let cell = |[a, b]: [f64; 2]| -> Option<bool> {
        let m = (a + b) / 2.0;
        let h = Interval::new(a - m, b - m)?;
        let cm = spine.curve.jet_box([m, m]);
        let ct = spine.curve.jet_box([a, b]);
        let speed = dot(ct[1], ct[1]).sqrt()?;
        if speed.lo() <= 0.0 {
            return None;
        }
        let mut carried = true;
        for (foot, support) in &feet {
            let fm = foot.jet_box(support, [m, m])?;
            let ft = foot.jet_box(support, [a, b])?;
            let v = |j: &JVec<Interval>, n: usize| -> V {
                core::array::from_fn(|k| if n == 0 { j[k].v } else { j[k].d[0] })
            };
            let w = sub(v(&fm, 0), cm[0]);
            let (x0, x1) = (sub(v(&ft, 0), ct[0]), sub(v(&ft, 1), ct[1]));
            let q1 = dot(w, w) - Interval::point(r * r) + two * dot(x0, x1) * h;
            let q2 = dot(w, cm[1]) + (dot(x1, ct[1]) + dot(x0, ct[2])) * h;
            let along_hi = q2.mag() / speed.lo();
            let along_lo = q2.abs().lo() / speed.hi();
            let q1_lo = q1.abs().lo();
            if along_lo > reach || q1_lo - along_hi * along_hi > reach * (2.0 * r + reach) {
                return Some(false);
            }
            // A NaN bound isn't carried either.
            let far = along_hi + (q1.mag() + along_hi * along_hi) / r;
            if far.is_nan() || far > reach {
                carried = false;
            }
        }
        carried.then_some(true)
    };
    let mut stack: Vec<([f64; 2], u32)> = (0..16)
        .map(|i| {
            let at = |i: i32| d0 + (d1 - d0) * f64::from(i) / 16.0;
            ([at(i), at(i + 1)], 0)
        })
        .collect();
    let mut visited = 0;
    while let Some((range, depth)) = stack.pop() {
        visited += 1;
        if visited > FEET_CELLS {
            return false;
        }
        match cell(range) {
            Some(true) => {}
            Some(false) => return false,
            None if depth < 12 => {
                let m = (range[0] + range[1]) / 2.0;
                stack.push(([range[0], m], depth + 1));
                stack.push(([m, range[1]], depth + 1));
            }
            None => return false,
        }
    }
    true
}

/// Whether feet `off` a banded pipe of `radius` are carried by it:
/// within [`FEET_REACH`] of the radius, and never where the distance
/// is unknown (`None`, a NaN foot included) or NaN.
fn within_reach(off: Option<f64>, radius: f64) -> bool {
    off.is_some_and(|d| d <= FEET_REACH * radius)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blend::convex::{Bend, bend};
    use crate::blend::rail::rail;
    use crate::blend::spec::resolve;
    use crate::blend::spine::spine;
    use crate::blend::tests::{block, edge_of, shaft, slanted, slot};
    use crate::blend::{BlendKind, EdgeBlend};
    use crate::name::{FaceRole, Name};
    use crate::topo::Body;

    /// The fillet surface of an edge, checked to hold both rails.
    fn fillet_of(b: &Body, edge: Name, r: f64) -> (Surface, Sense) {
        let spec = resolve(
            b,
            &[EdgeBlend {
                edge,
                kind: BlendKind::Fillet { radius: r },
            }],
        )
        .unwrap()
        .remove(0);
        // unmetered: a test
        let s = spine(b, &spec, r, &crate::work::Meter::free()).unwrap();
        let surfaces = spec
            .faces
            .map(|f| b.surface(b.face(f).unwrap().surface).unwrap().clone());
        let k = usize::from(matches!(surfaces[0], Surface::Pipe(_)));
        let feet = [0, 1].map(|j| s.foot(j, s.mid));
        let range = if s.curve.is_closed() {
            s.range
        } else {
            [s.mid - 0.3, s.mid + 0.3]
        };
        let (f, sense) = fillet_surface(&s, (&surfaces[k], k), range, feet).unwrap();
        for (j, surface) in surfaces.iter().enumerate() {
            // unmetered: a test
            let rl = rail(&s, surface, j, range, &crate::work::Meter::free()).unwrap();
            for i in 0..=10 {
                let t = range[0] + (range[1] - range[0]) * i as f64 / 10.0;
                let p = rl.curve.point(rl.param(t));
                assert!(f.distance(p) <= rl.tolerance + 1e-9, "{}", f.distance(p));
            }
        }
        (f, sense)
    }

    #[test]
    fn a_box_edge_is_rounded_by_a_cylinder_seamed_away_from_it() {
        let b = block();
        let (f, sense) = fillet_of(&b, edge_of(&b, FaceRole::PlusX, FaceRole::PlusZ), 0.2);
        assert_eq!(sense, Sense::Forward);
        let Surface::Cylinder(c) = &f else {
            panic!("{f:?}")
        };
        let x = f.frame().unwrap().x().get();
        // The seam points away from the edge, into the body.
        assert!(x.x < -0.7 && x.z < -0.7, "{x:?}");
        assert!((c.radius() - 0.2).abs() < 1e-15);
    }

    #[test]
    fn arcs_and_rims_are_rounded_by_tori() {
        let b = slot();
        let e = b
            .edges()
            .find(|&e| {
                bend(&b, e) == Ok(Bend::Convex)
                    && matches!(b.curve(b.edge(e).unwrap().curve), Some(Curve::Circle(_)))
            })
            .unwrap();
        let (f, _) = fillet_of(&b, b.edge(e).unwrap().name, 0.1);
        assert!(matches!(f, Surface::Torus(_)));
        let u = crate::blend::tests::boss();
        let foot = u
            .edges()
            .find(|&e| bend(&u, e) == Ok(Bend::Concave))
            .unwrap();
        let (f, sense) = fillet_of(&u, u.edge(foot).unwrap().name, 0.1);
        assert!(matches!(f, Surface::Torus(_)));
        assert_eq!(sense, Sense::Reversed);
    }

    #[test]
    fn rims_past_half_their_radius_are_rounded_by_bands() {
        use crate::geom::Rigid;
        use crate::name::OpKey;
        let (b, _) = crate::primitive::cylinder(OpKey(1), 1.0, 3.0, &Rigid::IDENTITY).unwrap();
        let rim = b.edges().next().unwrap();
        let n = b.edge(rim).unwrap().name;
        // Past half the rim's radius: a band, its normal away from the
        // spine as a torus's is.
        for r in [0.5, 0.6, 0.9, 0.999] {
            let (f, sense) = fillet_of(&b, n, r);
            assert!(matches!(f, Surface::Revolution(_)), "{r}: {f:?}");
            assert_eq!(sense, Sense::Forward);
        }
        // Below half, a torus as before.
        let (f, _) = fillet_of(&b, n, 0.49);
        assert!(matches!(f, Surface::Torus(_)));
    }

    #[test]
    fn other_spines_are_rounded_by_pipes() {
        let b = slanted();
        let rim = b
            .edges()
            .find(|&e| matches!(b.curve(b.edge(e).unwrap().curve), Some(Curve::Ellipse(_))))
            .unwrap();
        let (f, sense) = fillet_of(&b, b.edge(rim).unwrap().name, 0.2);
        assert!(matches!(f, Surface::Pipe(_)));
        assert_eq!(sense, Sense::Forward);
        let b = shaft();
        let foot = b
            .edges()
            .find(|&e| bend(&b, e) == Ok(Bend::Concave))
            .unwrap();
        let (f, sense) = fillet_of(&b, b.edge(foot).unwrap().name, 0.1);
        let Surface::Pipe(p) = &f else { panic!() };
        assert!(p.spine().period().is_some());
        assert_eq!(sense, Sense::Reversed);
    }

    #[test]
    fn feet_off_a_band_by_nan_or_past_reach_are_refused() {
        assert!(within_reach(Some(0.0), 1e-3));
        assert!(within_reach(Some(1e-6), 1e-3));
        assert!(!within_reach(Some(1.01e-6), 1e-3));
        assert!(!within_reach(Some(f64::NAN), 1e-3));
        assert!(!within_reach(None, 1e-3));
    }

    #[test]
    fn pipes_past_half_their_curvature_are_banded() {
        let b = crate::blend::tests::elliptic();
        let rim = b
            .edges()
            .find(|&e| {
                let x = b.edge(e).unwrap();
                matches!(b.curve(x.curve), Some(Curve::Ellipse(_)))
                    && b.vertex(x.start).unwrap().point.z > 0.5
            })
            .unwrap();
        let n = b.edge(rim).unwrap().name;
        // Past half the rim's least curvature radius (0.5): the pipe over
        // the band between its feet, less than half a turn, its normal
        // away from the spine.
        for r in [0.3, 0.4] {
            let (f, sense) = fillet_of(&b, n, r);
            let Surface::Pipe(p) = &f else {
                panic!("{r}: {f:?}")
            };
            let band = p.band().expect("banded");
            assert!(band[1] - band[0] < core::f64::consts::PI, "{band:?}");
            assert_eq!(sense, Sense::Forward);
        }
        // Below half, the whole turn as before.
        let (f, _) = fillet_of(&b, n, 0.2);
        let Surface::Pipe(p) = &f else { panic!() };
        assert_eq!(p.band(), None);
    }

    /// #2048 (ryukei 36.C): feet displaced only between the 65 samples
    /// of 34.A's guard are refused by the certified one. The elliptic
    /// rim's spine at r = 0.4 (banded) gets, on its planar face, a
    /// polyline pcurve of 1,024 spans through its own pcurve's points,
    /// which carries its feet; then one vertex midway between two
    /// samples (seeds 0..8 place it) is moved ten reaches off in u and v.
    /// At every sample the bumped feet are the unbumped ones, bit for
    /// bit, so the sampled guard can't see it.
    #[test]
    fn a_pipe_displaced_between_samples_is_refused() {
        use crate::geom::nurbs::{KnotVector, NurbsCurve2};
        use crate::geom::{Curve2, Point2};
        let b = crate::blend::tests::elliptic();
        let rim = b
            .edges()
            .find(|&e| {
                let x = b.edge(e).unwrap();
                matches!(b.curve(x.curve), Some(Curve::Ellipse(_)))
                    && b.vertex(x.start).unwrap().point.z > 0.5
            })
            .unwrap();
        let r = 0.4;
        let spec = resolve(
            &b,
            &[EdgeBlend {
                edge: b.edge(rim).unwrap().name,
                kind: BlendKind::Fillet { radius: r },
            }],
        )
        .unwrap()
        .remove(0);
        // unmetered: a test
        let s = spine(&b, &spec, r, &crate::work::Meter::free()).unwrap();
        let k = (0..2)
            .find(|&k| matches!(s.supports[k], Surface::Plane(_)))
            .expect("a planar face");
        let [d0, d1] = s.curve.domain();
        const SPANS: usize = 1024;
        let at = |i: usize| d0 + (d1 - d0) * i as f64 / SPANS as f64;
        let (pc, m) = &s.pcurves[k];
        let pts: Vec<Point2> = (0..=SPANS).map(|i| pc.point(m[0] + m[1] * at(i))).collect();
        let breaks: Vec<f64> = (0..=SPANS).map(at).collect();
        let mut mults = vec![1; SPANS + 1];
        mults[0] = 2;
        mults[SPANS] = 2;
        let knots = KnotVector::clamped(1, &breaks, &mults).unwrap();
        let polyline = |pts: Vec<Point2>| {
            let mut t = s.clone();
            let n = NurbsCurve2::new(knots.clone(), pts, None).unwrap();
            t.pcurves[k] = (Curve2::Nurbs2(Arc::new(n)), [0.0, 1.0]);
            t
        };
        let plain = polyline(pts.clone());
        assert!(feet_carried(&plain, [d0, d1]));
        let off = 10.0 * FEET_REACH * r;
        let samples: Vec<f64> = (0..=64)
            .map(|i| d0 + (d1 - d0) * f64::from(i) / 64.0)
            .collect();
        for seed in 0..8 {
            // Midway between samples 3 + 7 seed and the next.
            let j = (SPANS / 64) * (3 + 7 * seed) + SPANS / 128;
            let mut bumped = pts.clone();
            bumped[j] = Point2::new(bumped[j].x + off, bumped[j].y + off);
            let bumped = polyline(bumped);
            for &t in &samples {
                assert_eq!(bumped.foot(k, t), plain.foot(k, t), "seed {seed} at {t}");
            }
            assert!(!feet_carried(&bumped, [d0, d1]), "seed {seed}");
        }
    }

    #[test]
    fn an_open_spine_cut_beside_a_knot() {
        let circle = Curve::Circle(Circle::new(Frame::WORLD, 1.0).unwrap());
        let n = circle
            .to_nurbs([0.0, core::f64::consts::TAU])
            .unwrap()
            .0
            .to_clamped();
        let ks = n.knots().knots().to_vec();
        assert!(ks.len() >= 5, "{ks:?}");
        let least = 1e-4;
        let speed = |t: f64| n.eval(t).d1.length();
        let (i, j) = (1, ks.len() - 2);
        let (e0, e1) = (0.1 * least / speed(ks[i]), 0.1 * least / speed(ks[j]));
        // A tenth of the least span past a knot, the cut moves in to it;
        // well clear of it, or on it, it stays.
        let at = [ks[i], ks[j]];
        assert_eq!(clear_ends(&n, [ks[i] - e0, ks[j] + e1], least), at);
        let far = [ks[i] - 100.0 * e0, ks[j] + 100.0 * e1];
        assert_eq!(clear_ends(&n, far, least), far);
        assert_eq!(clear_ends(&n, [ks[i], ks[j]], least), [ks[i], ks[j]]);
        // Within one span no knot is near.
        let within = [ks[1] + 1e-7, ks[1] + 2e-7];
        assert_eq!(clear_ends(&n, within, least), within);
        // Nor does an end give up more than its margin.
        let short = [ks[1] - e0, ks[1] + 5.0 * e0];
        assert_eq!(clear_ends(&n, short, least)[0], short[0]);
        // The runs between a refined sliver's ends.
        let m = 0.5 * (ks[1] + ks[2]);
        let g = m + 0.1 * least / speed(m);
        let s = n.refine(&[m, g]).unwrap();
        let [d0, d1] = s.domain();
        assert_eq!(long_runs(&n, [d0, d1], |w| along(&n, w) < least), None);
        assert_eq!(
            long_runs(&s, [d0, d1], |w| along(&s, w) < least),
            Some(vec![[d0, m], [g, d1]])
        );
    }
}
