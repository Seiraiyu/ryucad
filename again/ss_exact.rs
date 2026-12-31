//! Closed-form surface–surface intersections.
//!
//! - **Coaxial pairs.** Two surfaces of revolution about one axis meet in
//!   circles about it, where their meridians (the curves they turn in a
//!   half-plane through the axis) cross: lines for planes across the
//!   axis, cylinders and cones, circles for spheres and tori. A plane is
//!   such a surface about any of its normals, and a sphere about any line
//!   through its centre, so a plane across an axis, a sphere centred on
//!   one, and two spheres are all coaxial pairs.
//! - **Plane–plane** is a line; **plane–cylinder** two lines, a tangent
//!   line or an ellipse (its stretches in the region, as rational
//!   quadratics, when its centre is outside the size box); **plane–cone** an ellipse, or a parabola or
//!   hyperbola as an exact rational quadratic, or rulings through the
//!   apex; a plane through a torus's axis cuts two circles.
//! - **Cylinder–cylinder** with parallel axes meet in lines; with equal
//!   radii and crossing axes in two ellipses, in the planes that bisect
//!   the axes. Two cones sharing an apex meet in rulings.
//!
//! Tangency follows explicit rules: meridians, sections or cones whose
//! gap is within [`LINEAR_RESOLUTION`] (or whose angles agree within
//! [`ANGULAR_RESOLUTION`]) touch, and the branch's tolerance covers the
//! gap. Everything else is left to tracing.

use super::SLACK;
use super::coincide::{off_axis, off_plane, parallel};
use super::ss::Raw;
use crate::geom::{
    Box3, Circle, Cone, Curve, Ellipse, Frame, KnotVector, Line, NurbsCurve, Point3, Surface,
    Vector3,
};
use crate::interval::Interval;
use crate::math;
use crate::tol::{
    ANGULAR_RESOLUTION, LINEAR_RESOLUTION, SIZE_BOX_HALF, TOUCH_TOLERANCE, in_size_box, touch_reach,
};
use core::f64::consts::{FRAC_PI_4, PI, TAU};
use std::sync::Arc;

mod ruled;
#[cfg(test)]
pub(crate) use ruled::TRIED as RULED_TRIED;
pub(crate) use ruled::ruled;

/// What a pair's closed form gives.
#[derive(Debug)]
pub(crate) enum Exact {
    /// Its branches and points.
    Meet(Vec<Raw>, Vec<Point3>),
    /// The pair has one, given up because a curve that may meet the
    /// region couldn't be built or placed.
    Lost,
    /// The pair has none.
    None,
}

/// The closed form for this pair, if it has one.
pub(crate) fn exact(a: &Surface, b: &Surface, region: &Box3) -> Exact {
    let mut out = Out::new(region);
    match closed_form(a, b, &mut out) {
        None => Exact::None,
        Some(()) => match out.finish() {
            Some((branches, points)) => Exact::Meet(branches, points),
            None => Exact::Lost,
        },
    }
}

/// [`exact`] into `out`: `None` where the pair has no closed form.
fn closed_form(a: &Surface, b: &Surface, out: &mut Out) -> Option<()> {
    let (a, b) = if rank(a) <= rank(b) { (a, b) } else { (b, a) };
    if let Some(axis) = common_axis(a, b) {
        meridians(a, b, &axis, out);
        return Some(());
    }
    let (fa, fb) = (a.frame()?, b.frame()?);
    match (a, b) {
        (Surface::Plane(_), Surface::Plane(_)) => plane_plane(fa, fb, out),
        (Surface::Plane(_), Surface::Cylinder(c)) => plane_cylinder(fa, fb, c.radius(), out),
        (Surface::Plane(_), Surface::Cone(c)) => plane_cone(fa, fb, c, out),
        (Surface::Plane(_), Surface::Torus(t)) => {
            let n = fa.z();
            let through = n.dot(fb.z()).abs() <= ANGULAR_RESOLUTION
                && off_plane(fa, fb.origin()) <= LINEAR_RESOLUTION;
            if !through {
                return None;
            }
            let gap = off_plane(fa, fb.origin());
            let m = fb.z().get().cross(n.get()).normalize()?.get();
            for side in [1.0, -1.0] {
                let centre = fb.origin() + m * (side * t.major());
                let frame = Frame::new(centre, n.get(), m * side).ok()?;
                out.circle(frame, t.minor(), false, gap);
            }
        }
        (Surface::Cylinder(x), Surface::Cylinder(y)) => {
            if parallel(fa.z(), fb.z()) {
                parallel_cylinders(fa, x.radius(), fb, y.radius(), out);
            } else {
                crossing_cylinders(fa, x.radius(), fb, y.radius(), out)?;
            }
        }
        (Surface::Cone(x), Surface::Cone(y)) => apex_cones(fa, x, fb, y, out)?,
        _ => return None,
    }
    Some(())
}

/// The order pairs are taken in: plane, cylinder, cone, sphere, torus.
fn rank(s: &Surface) -> u8 {
    match s {
        Surface::Plane(_) => 0,
        Surface::Cylinder(_) => 1,
        Surface::Cone(_) => 2,
        Surface::Sphere(_) => 3,
        _ => 4,
    }
}

fn tolerance(gap: f64) -> f64 {
    LINEAR_RESOLUTION.max(gap + SLACK)
}

/// The branches and points found so far, kept to those meeting the
/// region.
struct Out {
    region: Box3,
    /// The region as given: what must be proven empty before a stretch is
    /// left out.
    within: Box3,
    branches: Vec<Raw>,
    points: Vec<Point3>,
    /// A curve that may meet the region couldn't be built or placed: the
    /// closed form is given up, never answered without it.
    lost: bool,
}

impl Out {
    fn new(region: &Box3) -> Self {
        Self {
            region: region.grow(LINEAR_RESOLUTION),
            within: *region,
            branches: Vec::new(),
            points: Vec::new(),
            lost: false,
        }
    }

    /// What was found, or `None` where a curve was lost.
    fn finish(self) -> Option<(Vec<Raw>, Vec<Point3>)> {
        (!self.lost).then_some((self.branches, self.points))
    }

    /// The rational quadratic a stretch of a section makes.
    /// `unsampled`: see [`Raw::unsampled`].
    fn conic(&mut self, curve: Option<NurbsCurve>, unsampled: bool) {
        let Some(curve) = curve else {
            self.lost = true;
            return;
        };
        let domain = curve.domain();
        self.branches.push(Raw {
            curve: Curve::Nurbs(Arc::new(curve)),
            range: domain,
            tangent: false,
            tolerance: LINEAR_RESOLUTION,
            unsampled,
        });
    }

    fn inside(&self, p: Point3) -> bool {
        let (lo, hi) = (self.region.min(), self.region.max());
        (lo.x..=hi.x).contains(&p.x) && (lo.y..=hi.y).contains(&p.y) && (lo.z..=hi.z).contains(&p.z)
    }

    fn point(&mut self, p: Point3) {
        if self.inside(p) {
            self.points.push(p);
        }
    }

    /// The line through `origin` along `dir` (from `origin` on, for a
    /// ray), as far as it crosses the region.
    fn line(&mut self, origin: Point3, dir: Vector3, ray: bool, tangent: bool, gap: f64) {
        let Some(dir) = dir.normalize() else {
            self.lost = true;
            return;
        };
        let d = dir.get();
        let (lo, hi) = (self.region.min(), self.region.max());
        let (mut t0, mut t1) = (if ray { 0.0 } else { f64::NEG_INFINITY }, f64::INFINITY);
        for (o, d, lo, hi) in [
            (origin.x, d.x, lo.x, hi.x),
            (origin.y, d.y, lo.y, hi.y),
            (origin.z, d.z, lo.z, hi.z),
        ] {
            if d.abs() < 1e-300 {
                if o < lo || o > hi {
                    return;
                }
                continue;
            }
            let (a, b) = ((lo - o) / d, (hi - o) / d);
            t0 = t0.max(a.min(b));
            t1 = t1.min(a.max(b));
        }
        if t1 - t0 <= LINEAR_RESOLUTION {
            return;
        }
        let Ok(line) = Line::new(origin + d * t0, d) else {
            self.lost = true;
            return;
        };
        self.branches.push(Raw {
            curve: Curve::Line(line),
            range: [0.0, t1 - t0],
            tangent,
            tolerance: tolerance(gap),
            unsampled: false,
        });
    }

    fn closed(&mut self, curve: Curve, tangent: bool, gap: f64) {
        let near = self
            .region
            .grow(tolerance(gap) + touch_reach(TOUCH_TOLERANCE));
        if curve.bounds([0.0, TAU]).intersects(&self.region) && may_enter(&curve, &near) {
            self.branches.push(Raw {
                curve,
                range: [0.0, TAU],
                tangent,
                tolerance: tolerance(gap),
                unsampled: false,
            });
        }
    }

    fn circle(&mut self, frame: Frame, r: f64, tangent: bool, gap: f64) {
        match Circle::new(frame, r) {
            Ok(c) => self.closed(Curve::Circle(c), tangent, gap),
            Err(_) => self.lost = true,
        }
    }
}

/// How many times [`may_enter`] halves a closed curve: arcs of a 512th of
/// a turn, whose boxes stand off them by 2e-5 of its larger radius.
const ARC_DEPTH: u32 = 9;

/// Whether a circle or an ellipse may enter `near`: false only where
/// arcs covering all of it have boxes that miss it (#2414). One round a
/// small region, metres off all the way, is boxed over it: its pcurves
/// were fitted to full tolerance and then no part of it kept.
fn may_enter(curve: &Curve, near: &Box3) -> bool {
    let radius = match curve {
        Curve::Circle(c) => c.radius(),
        Curve::Ellipse(e) => e.major().max(e.minor()),
        _ => return true,
    };
    // An arc lies within `max |p''| h² / 2` of its chord, `h` its half
    // angle; the rest is the rounding of its ends.
    let meets = |lo: f64, hi: f64| {
        let half = 0.5 * (hi - lo);
        let (p, q) = (curve.point(lo), curve.point(hi));
        let rounding = 1e-14 * (radius + p.to_vector().length());
        Box3::new(p, q)
            .grow(radius * half * half * 0.5 * (1.0 + 1e-12) + rounding)
            .intersects(near)
    };
    let mut arcs = vec![(0.0, TAU, 0)];
    while let Some((lo, hi, depth)) = arcs.pop() {
        if !meets(lo, hi) {
            continue;
        }
        if depth == ARC_DEPTH {
            return true;
        }
        let mid = 0.5 * (lo + hi);
        arcs.push((mid, hi, depth + 1));
        arcs.push((lo, mid, depth + 1));
    }
    false
}

/// An axis both surfaces turn about, as a frame whose `z` is the axis,
/// when there is one.
fn common_axis(a: &Surface, b: &Surface) -> Option<Frame> {
    let axial = |s: &Surface| {
        matches!(
            s,
            Surface::Cylinder(_) | Surface::Cone(_) | Surface::Torus(_)
        )
    };
    let (fa, fb) = (*a.frame()?, *b.frame()?);
    let on_axis = |f: &Frame, p: Point3| off_axis(f, p) <= LINEAR_RESOLUTION;
    match (a, b) {
        (Surface::Plane(_), Surface::Plane(_)) => None,
        (Surface::Plane(_), Surface::Sphere(_)) => {
            Frame::new(fb.origin(), fa.z().get(), fa.x().get()).ok()
        }
        (Surface::Plane(_), s) if axial(s) => parallel(fa.z(), fb.z()).then_some(fb),
        (Surface::Sphere(_), Surface::Sphere(_)) => {
            let z = (fb.origin() - fa.origin())
                .normalize()
                .map_or(fa.z().get(), |u| u.get());
            Frame::new(fa.origin(), z, fa.x().get())
                .or_else(|_| Frame::new(fa.origin(), z, fa.y().get()))
                .ok()
        }
        (Surface::Sphere(_), s) if axial(s) => on_axis(&fb, fa.origin()).then_some(fb),
        (s, Surface::Sphere(_)) if axial(s) => on_axis(&fa, fb.origin()).then_some(fa),
        (s, t) if axial(s) && axial(t) => {
            (parallel(fa.z(), fb.z()) && on_axis(&fa, fb.origin()) && on_axis(&fb, fa.origin()))
                .then_some(fa)
        }
        _ => None,
    }
}

/// A surface's meridian in the half-plane `(ρ, z)` about an axis frame.
#[derive(Clone, Copy, Debug)]
enum Meridian {
    /// `p + t d`, `d` a unit vector, for every `t` or (a ray) `t >= 0`.
    Line {
        p: [f64; 2],
        d: [f64; 2],
        ray: bool,
    },
    Circle {
        c: [f64; 2],
        r: f64,
    },
}

fn meridian(s: &Surface, axis: &Frame) -> Option<Meridian> {
    let f = s.frame()?;
    let height = |p: Point3| (p - axis.origin()).dot(axis.z().get());
    Some(match s {
        Surface::Plane(_) => Meridian::Line {
            p: [0.0, height(f.origin())],
            d: [1.0, 0.0],
            ray: true,
        },
        Surface::Cylinder(c) => Meridian::Line {
            p: [c.radius(), 0.0],
            d: [0.0, 1.0],
            ray: false,
        },
        Surface::Cone(c) => {
            let apex = f.origin() + f.z().get() * c.apex_v();
            let (sin, cos) = math::sin_cos(c.half_angle());
            let up = if f.z().dot(axis.z()) > 0.0 { 1.0 } else { -1.0 };
            Meridian::Line {
                p: [0.0, height(apex)],
                d: [sin, up * cos],
                ray: true,
            }
        }
        Surface::Sphere(c) => Meridian::Circle {
            c: [0.0, height(f.origin())],
            r: c.radius(),
        },
        Surface::Torus(t) => Meridian::Circle {
            c: [t.major(), height(f.origin())],
            r: t.minor(),
        },
        _ => return None,
    })
}

/// Where two meridians cross: `(point, tangent, gap)`.
fn cross_meridians(a: Meridian, b: Meridian) -> Vec<([f64; 2], bool, f64)> {
    let cross = |u: [f64; 2], v: [f64; 2]| u[0] * v[1] - u[1] * v[0];
    let sub = |u: [f64; 2], v: [f64; 2]| [u[0] - v[0], u[1] - v[1]];
    let len = |u: [f64; 2]| math::hypot(u[0], u[1]);
    let along = |p: [f64; 2], d: [f64; 2], t: f64| [p[0] + d[0] * t, p[1] + d[1] * t];
    let mut out = Vec::new();
    match (a, b) {
        (
            Meridian::Line { p, d, ray },
            Meridian::Line {
                p: q,
                d: e,
                ray: ray2,
            },
        ) => {
            let det = cross(d, e);
            if det.abs() <= ANGULAR_RESOLUTION {
                return out;
            }
            let w = sub(q, p);
            let (t, s) = (cross(w, e) / det, cross(w, d) / det);
            if (!ray || t >= -LINEAR_RESOLUTION) && (!ray2 || s >= -LINEAR_RESOLUTION) {
                out.push((along(p, d, t), false, 0.0));
            }
        }
        (Meridian::Line { p, d, ray }, Meridian::Circle { c, r })
        | (Meridian::Circle { c, r }, Meridian::Line { p, d, ray }) => {
            let q = sub(p, c);
            let b = d[0] * q[0] + d[1] * q[1];
            let dist = cross(q, d).abs();
            if dist > r + LINEAR_RESOLUTION {
                return out;
            }
            let gap = (dist - r).abs();
            let ts: Vec<(f64, bool)> = if gap <= LINEAR_RESOLUTION {
                vec![(-b, true)]
            } else {
                let h = math::sqrt(r * r - dist * dist);
                vec![(-b - h, false), (-b + h, false)]
            };
            for (t, tangent) in ts {
                if !ray || t >= -LINEAR_RESOLUTION {
                    out.push((along(p, d, t), tangent, if tangent { gap } else { 0.0 }));
                }
            }
        }
        (Meridian::Circle { c, r }, Meridian::Circle { c: k, r: s }) => {
            let v = sub(k, c);
            let d = len(v);
            if d <= LINEAR_RESOLUTION
                || d > r + s + LINEAR_RESOLUTION
                || d < (r - s).abs() - LINEAR_RESOLUTION
            {
                return out;
            }
            let u = [v[0] / d, v[1] / d];
            let outer = (d - (r + s)).abs();
            let inner = (d - (r - s).abs()).abs();
            if outer <= LINEAR_RESOLUTION {
                out.push((along(c, u, r), true, outer));
            } else if inner <= LINEAR_RESOLUTION {
                let side = if r >= s { r } else { -r };
                out.push((along(c, u, side), true, inner));
            } else {
                let a = (d * d + r * r - s * s) / (2.0 * d);
                let h = math::sqrt((r * r - a * a).max(0.0));
                let m = along(c, u, a);
                out.push(([m[0] - u[1] * h, m[1] + u[0] * h], false, 0.0));
                out.push(([m[0] + u[1] * h, m[1] - u[0] * h], false, 0.0));
            }
        }
    }
    out
}

/// A coaxial pair: circles about the axis where the meridians cross, and
/// points where they cross on the axis.
fn meridians(a: &Surface, b: &Surface, axis: &Frame, out: &mut Out) {
    let (Some(ma), Some(mb)) = (meridian(a, axis), meridian(b, axis)) else {
        out.lost = true;
        return;
    };
    for ([rho, z], tangent, gap) in cross_meridians(ma, mb) {
        let centre = axis.origin() + axis.z().get() * z;
        if rho < -LINEAR_RESOLUTION {
            continue;
        }
        if rho <= LINEAR_RESOLUTION {
            out.point(centre);
            continue;
        }
        match Frame::new(centre, axis.z().get(), axis.x().get()) {
            Ok(frame) => out.circle(frame, rho, tangent, gap),
            Err(_) => out.lost = true,
        }
    }
}

fn plane_plane(f: &Frame, g: &Frame, out: &mut Out) {
    let (n1, n2) = (f.z().get(), g.z().get());
    let d = n1.cross(n2);
    let len2 = d.length_squared();
    if d.length() <= ANGULAR_RESOLUTION {
        return;
    }
    let (h1, h2) = (
        n1.dot(f.origin().to_vector()),
        n2.dot(g.origin().to_vector()),
    );
    let p = Point3::ORIGIN + (n2.cross(d) * h1 + d.cross(n1) * h2) / len2;
    out.line(p, d, false, false, 0.0);
}

/// A plane and a cylinder whose axis is not along its normal.
fn plane_cylinder(f: &Frame, g: &Frame, r: f64, out: &mut Out) {
    let (n, z) = (f.z().get(), g.z().get());
    let cz = n.dot(z);
    let delta = n.dot(g.origin() - f.origin());
    if cz.abs() <= ANGULAR_RESOLUTION {
        let foot = g.origin() - n * delta;
        if delta.abs() > r + LINEAR_RESOLUTION {
            return;
        }
        let gap = (delta.abs() - r).abs();
        if gap <= LINEAR_RESOLUTION {
            out.line(foot, z, false, true, gap);
            return;
        }
        let w = math::sqrt(r * r - delta * delta);
        let Some(m) = n.cross(z).normalize() else {
            out.lost = true;
            return;
        };
        out.line(foot + m.get() * w, z, false, false, 0.0);
        out.line(foot - m.get() * w, z, false, false, 0.0);
        return;
    }
    // Within a hair of along the axis (a part placed by a pose written in
    // single precision, its edge's round tangent to the board it stands
    // on: issue #436), a cylinder whose side keeps within resolution of
    // the plane all through the region touches it along the generator
    // nearest it: the exact section is an ellipse hundreds of metres
    // long, whose turn inside the region parts nothing.
    if cz.abs() <= super::coincide::PLANE_TILT {
        let ts = out.region.corners().map(|c| (c - g.origin()).dot(z));
        let lo = ts.iter().copied().fold(f64::INFINITY, f64::min);
        let hi = ts.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let gap = |t: f64| ((delta + cz * t).abs() - r).abs();
        let (d0, d1) = (delta + cz * lo, delta + cz * hi);
        let worst = gap(lo).max(gap(hi));
        if lo <= hi
            && d0 * d1 > 0.0
            && worst <= LINEAR_RESOLUTION
            && let Some(m) = (n - z * cz).normalize()
        {
            let mid = 0.5 * (lo + hi);
            let side = if delta + cz * mid > 0.0 { 1.0 } else { -1.0 };
            let foot = g.origin() + z * mid - m.get() * (side * r);
            out.line(foot, z, false, true, worst);
            return;
        }
    }
    // Within resolution of square to the axis (the cosine rounding to 1,
    // or past it), the section's ellipse is a circle of radius `r` in
    // the plane, its gap the edge's tolerance (#157).
    let gap = (r / cz.abs() - r).abs();
    if gap <= LINEAR_RESOLUTION {
        let centre = g.origin() - z * (delta / cz);
        let x = n
            .cross(z)
            .normalize()
            .map_or(g.x().get(), |m| n.cross(m.get()));
        match Frame::new(centre, n, x) {
            Ok(frame) => out.circle(frame, r, false, gap),
            Err(_) => out.lost = true,
        }
        return;
    }
    match oblique_section(f, g, r) {
        Some(e) => out.closed(Curve::Ellipse(e), false, 0.0),
        // A plane nearly along the axis cuts an ellipse whose centre is
        // outside the size box: its stretches in the region instead.
        None => {
            let section = Section::new(f, g, r);
            for run in section.runs(out) {
                out.conic(section.nurbs(run), false);
            }
        }
    }
}

/// A plane's oblique section of a cylinder, `P(c) = centre + ex cx +
/// ey cy` over the unit circle `c = (cos u, sin u)` of the cylinder's
/// frame: `ex` and `ey` are the frame's `x` and `y` scaled by the radius
/// and lifted along the axis onto the plane. The map is affine, so arcs
/// of the circle go to exact rational quadratic arcs.
struct Section {
    centre: Point3,
    ex: Vector3,
    ey: Vector3,
}

impl Section {
    fn new(f: &Frame, g: &Frame, r: f64) -> Self {
        let (n, z) = (f.z().get(), g.z().get());
        let cz = n.dot(z);
        let lift = |v: Vector3| v * r - z * (r * n.dot(v) / cz);
        Self {
            centre: g.origin() + z * (n.dot(f.origin() - g.origin()) / cz),
            ex: lift(g.x().get()),
            ey: lift(g.y().get()),
        }
    }

    fn at(&self, cx: f64, cy: f64) -> Point3 {
        self.centre + self.ex * cx + self.ey * cy
    }

    fn point(&self, u: f64) -> Point3 {
        let (s, c) = math::sin_cos(u);
        self.at(c, s)
    }

    /// The stretches of the section in the region, cut where it crosses
    /// the region's planes: each coordinate is `A + B cos u + C sin u`,
    /// so each plane is crossed at most twice, in closed form.
    fn runs(&self, out: &Out) -> Vec<[f64; 2]> {
        let (lo, hi) = (out.region.min(), out.region.max());
        let (c, x, y) = (self.centre, self.ex, self.ey);
        let mut cuts = Vec::new();
        for (a, b, s, bounds) in [
            (c.x, x.x, y.x, [lo.x, hi.x]),
            (c.y, x.y, y.y, [lo.y, hi.y]),
            (c.z, x.z, y.z, [lo.z, hi.z]),
        ] {
            let m = math::hypot(b, s);
            if m == 0.0 {
                continue;
            }
            let phi = math::atan2(s, b);
            for v in bounds {
                let k = (v - a) / m;
                if k.abs() <= 1.0 {
                    let psi = math::acos(k);
                    cuts.extend([phi + psi, phi - psi].map(|u| u.rem_euclid(TAU)));
                }
            }
        }
        cuts.sort_by(f64::total_cmp);
        if cuts.is_empty() {
            return if out.inside(self.point(0.0)) {
                vec![[0.0, TAU]]
            } else {
                Vec::new()
            };
        }
        let mut runs = Vec::new();
        for (i, &a) in cuts.iter().enumerate() {
            let b = cuts.get(i + 1).copied().unwrap_or(cuts[0] + TAU);
            if b - a > 0.0 && out.inside(self.point((a + b) / 2.0)) {
                runs.push([a, b]);
            }
        }
        runs
    }

    /// The section over `[u0, u1]` as a rational quadratic NURBS whose
    /// knots are the angles where its pieces meet, each the image of a
    /// circular arc in the half-angle form. Pieces are halved until
    /// every control point is in the size box.
    fn nurbs(&self, [u0, u1]: [f64; 2]) -> Option<NurbsCurve> {
        let count = ((u1 - u0) / FRAC_PI_4).ceil().max(1.0) as usize;
        let mut breaks: Vec<f64> = (0..=count)
            .map(|i| u0 + (u1 - u0) * i as f64 / count as f64)
            .collect();
        breaks[count] = u1;
        for _ in 0..MAX_HALVINGS {
            let mut points = Vec::new();
            let mut weights = Vec::new();
            let mut bad = None;
            for (i, w) in breaks.windows(2).enumerate() {
                let (a, b) = (w[0], w[1]);
                let half = (b - a) / 2.0;
                let mid = a + half;
                let cw = math::cos(half);
                let (sa, ca) = math::sin_cos(a);
                let (sm, cm) = math::sin_cos(mid);
                let (sb, cb) = math::sin_cos(b);
                let ctl = [(ca, sa, 1.0), (cm / cw, sm / cw, cw), (cb, sb, 1.0)];
                for (k, &(cx, cy, wk)) in ctl.iter().enumerate() {
                    if i > 0 && k == 0 {
                        continue;
                    }
                    let p = self.at(cx, cy);
                    if !in_size_box(p) {
                        bad = Some(i);
                    }
                    points.push(p);
                    weights.push(wk);
                }
            }
            match bad {
                Some(i) => {
                    let m = (breaks[i] + breaks[i + 1]) / 2.0;
                    breaks.insert(i + 1, m);
                }
                None => {
                    let mut mults = vec![2; breaks.len()];
                    mults[0] = 3;
                    *mults.last_mut()? = 3;
                    let knots = KnotVector::clamped(2, &breaks, &mults).ok()?;
                    return NurbsCurve::new(knots, points, Some(weights)).ok();
                }
            }
        }
        None
    }
}

/// The ellipse a plane cuts across a cylinder's axis: centred where the
/// axis meets the plane, with the cylinder's radius across the axis and
/// `r / |n·z|` along the plane's steepest slope.
fn oblique_section(f: &Frame, g: &Frame, r: f64) -> Option<Ellipse> {
    let (n, z) = (f.z().get(), g.z().get());
    let cz = n.dot(z);
    let centre = g.origin() + z * (n.dot(f.origin() - g.origin()) / cz);
    let m = n.cross(z).normalize()?.get();
    let e = n.cross(m);
    let frame = Frame::new(centre, n, e).ok()?;
    Ellipse::new(frame, r / cz.abs(), r).ok()
}

/// Cylinders with parallel axes: the sections across the axes are
/// circles, and each point where they cross is a line along the axes.
fn parallel_cylinders(f: &Frame, r1: f64, g: &Frame, r2: f64, out: &mut Out) {
    let local = f.to_local(g.origin());
    let c1 = Meridian::Circle {
        c: [0.0, 0.0],
        r: r1,
    };
    let c2 = Meridian::Circle {
        c: [local.x, local.y],
        r: r2,
    };
    for ([x, y], tangent, gap) in cross_meridians(c1, c2) {
        out.line(f.to_world(x, y, 0.0), f.z().get(), false, tangent, gap);
    }
}

/// Cylinders of equal radius whose axes cross: two ellipses, in the
/// planes through the crossing that bisect the axes. Other crossing
/// cylinders have no closed form.
fn crossing_cylinders(f: &Frame, r1: f64, g: &Frame, r2: f64, out: &mut Out) -> Option<()> {
    if (r1 - r2).abs() > LINEAR_RESOLUTION {
        return None;
    }
    let (z1, z2) = (f.z().get(), g.z().get());
    let w = z1.dot(z2);
    let d = g.origin() - f.origin();
    let (a, b) = (d.dot(z1), d.dot(z2));
    let den = 1.0 - w * w;
    let (s, t) = ((a - w * b) / den, (w * a - b) / den);
    let (p, q) = (f.origin() + z1 * s, g.origin() + z2 * t);
    if p.distance(q) > LINEAR_RESOLUTION {
        return None;
    }
    let o = p + (q - p) * 0.5;
    for normal in [z1 - z2, z1 + z2] {
        let plane = Frame::new(o, normal, z1.cross(normal)).ok()?;
        match oblique_section(&plane, f, r1) {
            Some(e) => out.closed(Curve::Ellipse(e), false, p.distance(q)),
            None => out.lost = true,
        }
    }
    Some(())
}

/// A cylinder continuing a torus's tube (plan 20.B, question 931): the
/// cylinder's radius is the torus's minor radius, and its axis is the
/// tangent to the major circle at a point `p`, in the torus's middle
/// plane, each within [`LINEAR_RESOLUTION`] (and square to the torus's
/// axis within [`ANGULAR_RESOLUTION`]). They meet tangentially all along
/// the minor circle at `p`, and across a closed loop on the cylinder's
/// inner half through that circle's top and bottom ([`tube_loop`]). Not
/// one of [`exact`]'s pairs: tried only once the trace fails
/// (`ss::meet`), so every pair that traces keeps its result. `None` for
/// any other cylinder and torus.
pub(crate) fn tube(a: &Surface, b: &Surface, region: &Box3) -> Option<(Vec<Raw>, Vec<Point3>)> {
    let (sc, st) = match (a, b) {
        (Surface::Cylinder(_), Surface::Torus(_)) => (a, b),
        (Surface::Torus(_), Surface::Cylinder(_)) => (b, a),
        _ => return None,
    };
    let (Surface::Cylinder(c), Surface::Torus(t)) = (sc, st) else {
        return None;
    };
    let (fc, ft) = (sc.frame()?, st.frame()?);
    let (big, r) = (t.major(), t.minor());
    let (dir, axis) = (fc.z().get(), ft.z().get());
    let gap_r = (c.radius() - r).abs();
    if gap_r > LINEAR_RESOLUTION || dir.dot(axis).abs() > ANGULAR_RESOLUTION {
        return None;
    }
    // The cylinder's axis in the torus's middle plane, its point nearest
    // the torus's axis on the major circle.
    let lift = off_plane(ft, fc.origin());
    let centre = ft.origin();
    let o = fc.origin();
    let foot = o + dir * (centre - o).dot(dir);
    let out = foot - centre;
    let radial = out - axis * out.dot(axis);
    let gap_big = (radial.length() - big).abs();
    if lift > LINEAR_RESOLUTION || gap_big > LINEAR_RESOLUTION {
        return None;
    }
    let n = radial.normalize()?.get();
    let gap = gap_r.max(lift).max(gap_big);
    let p = centre + n * big;
    let mut found = Out::new(region);
    found.circle(Frame::new(p, dir, n).ok()?, r, true, gap);
    let lp = tube_loop(p, n, dir, axis, big, r)?;
    found.closed(Curve::Nurbs(Arc::new(lp)), false, gap);
    found.finish()
}

/// The tube contact's loop (see [`tube`]): `p − r sin²α n + 2√(R r) sin α
/// t + r cos α √(1 + sin²α) z` over `α` in `[0, 2π]`, as cubic Hermite
/// spans through its exact points and tangents, fine enough that the
/// Hermite error bound, `h⁴/384` times the fourth derivative (at most
/// about `2√(R r) + 16 r`), is a quarter resolution. `ss::with_pcurves`
/// then grows the branch's tolerance to its certified pcurve bounds.
fn tube_loop(
    p: Point3,
    n: Vector3,
    t: Vector3,
    z: Vector3,
    big: f64,
    r: f64,
) -> Option<NurbsCurve> {
    let k = 2.0 * math::sqrt(big * r);
    let size = k + 16.0 * r;
    let h = math::sqrt(math::sqrt(96.0 * LINEAR_RESOLUTION / size));
    let spans = ((TAU / h).ceil() as usize).max(16);
    let at = |a: f64| -> (Point3, Vector3) {
        let (s, c) = math::sin_cos(a);
        let q = math::sqrt(1.0 + s * s);
        let point = p + n * (-r * s * s) + t * (k * s) + z * (r * c * q);
        let d = n * (-2.0 * r * s * c) + t * (k * c) + z * (-2.0 * r * s * s * s / q);
        (point, d)
    };
    let step = TAU / spans as f64;
    let mut breaks: Vec<f64> = (0..=spans).map(|i| step * i as f64).collect();
    breaks[spans] = TAU;
    let mut points = Vec::with_capacity(3 * spans + 1);
    for i in 0..spans {
        let (a, b) = (breaks[i], breaks[i + 1]);
        let w = b - a;
        let (pa, da) = at(a);
        // The loop closes: its last end is its first, bit for bit.
        let (pb, db) = if i + 1 == spans { at(0.0) } else { at(b) };
        if i == 0 {
            points.push(pa);
        }
        points.push(pa + da * (w / 3.0));
        points.push(pb - db * (w / 3.0));
        points.push(pb);
    }
    let mut mults = vec![3; spans + 1];
    mults[0] = 4;
    mults[spans] = 4;
    let knots = KnotVector::clamped(3, &breaks, &mults).ok()?;
    NurbsCurve::new(knots, points, None).ok()
}

/// Two cones sharing an apex, not coaxial: the rulings along directions
/// `d` with `d·z1 = cos α1` and `d·z2 = cos α2`, or the apex alone.
fn apex_cones(f: &Frame, x: &Cone, g: &Frame, y: &Cone, out: &mut Out) -> Option<()> {
    let apex = |f: &Frame, c: &Cone| f.origin() + f.z().get() * c.apex_v();
    let (a1, a2) = (apex(f, x), apex(g, y));
    if a1.distance(a2) > LINEAR_RESOLUTION {
        return None;
    }
    let (z1, z2) = (f.z().get(), g.z().get());
    let w = z1.dot(z2);
    let (c1, c2) = (math::cos(x.half_angle()), math::cos(y.half_angle()));
    let den = 1.0 - w * w;
    let (a, b) = ((c1 - w * c2) / den, (c2 - w * c1) / den);
    let e = z1.cross(z2).normalize()?.get();
    let c2sq = 1.0 - (a * a + b * b + 2.0 * a * b * w);
    let base = z1 * a + z2 * b;
    if c2sq < -ANGULAR_RESOLUTION {
        out.point(a1);
    } else if c2sq <= ANGULAR_RESOLUTION * ANGULAR_RESOLUTION {
        out.line(a1, base, true, true, a1.distance(a2));
    } else {
        let c = math::sqrt(c2sq);
        out.line(a1, base + e * c, true, false, a1.distance(a2));
        out.line(a1, base - e * c, true, false, a1.distance(a2));
    }
    Some(())
}

/// A plane and a cone whose axis is not along its normal. Each ruling
/// `apex + ρ d(u)`, `d(u) = cos α z + sin α radial(u)`, meets the plane
/// `n·(p - apex) = h` at `ρ = h / (n·d(u))`, so the curve is
/// `P(u) = apex + d(u) h / (n·d(u))` wherever `n·d(u)` has the sign of
/// `h`: all round for an ellipse, an open stretch for a parabola or a
/// hyperbola's one branch on this nappe. Through the apex it is rulings.
fn plane_cone(f: &Frame, g: &Frame, cone: &Cone, out: &mut Out) {
    let n = f.z().get();
    let (x, y, z) = (g.x().get(), g.y().get(), g.z().get());
    let apex = g.origin() + z * cone.apex_v();
    let h = n.dot(f.origin() - apex);
    let (sa, ca) = math::sin_cos(cone.half_angle());
    // n·d(u) = A + M cos(u - φ).
    let (a, b, c) = (ca * n.dot(z), sa * n.dot(x), sa * n.dot(y));
    let m = math::hypot(b, c);
    let phi = math::atan2(c, b);
    let ruling = |u: f64| z * ca + g.radial(u) * sa;
    if h.abs() <= LINEAR_RESOLUTION {
        let gap = h.abs();
        if m < a.abs() * (1.0 - ANGULAR_RESOLUTION) {
            out.point(apex);
        } else if m <= a.abs() * (1.0 + ANGULAR_RESOLUTION) {
            let u = if a > 0.0 { phi + PI } else { phi };
            out.line(apex, ruling(u), true, true, gap);
        } else {
            let psi = math::acos(-a / m);
            out.line(apex, ruling(phi + psi), true, false, gap);
            out.line(apex, ruling(phi - psi), true, false, gap);
        }
        return;
    }
    let s = h.signum();
    let closed = m < a.abs() && s * a > 0.0;
    if closed && let Some(e) = cone_ellipse(n, z, apex, h, ca) {
        out.closed(Curve::Ellipse(e), false, 0.0);
        return;
    }
    let range = if m <= a.abs() {
        if s * a <= 0.0 {
            return;
        }
        [phi - PI, phi + PI]
    } else {
        let psi = math::acos((-a / m).clamp(-1.0, 1.0));
        if s > 0.0 {
            [phi - psi, phi + psi]
        } else {
            [phi + psi, phi + TAU - psi]
        }
    };
    let conic = Conic {
        apex,
        frame: *g,
        sa,
        ca,
        n,
        h,
    };
    let Some(runs) = conic.runs(range, out) else {
        out.lost = true;
        return;
    };
    for (run, unsampled) in runs {
        out.conic(conic.nurbs(run), unsampled);
    }
}

/// The closed section of a cone, from the conic in the plane's
/// coordinates: with `e1` the axis's direction in the plane, `e2` across
/// it and `(s, t)` coordinates from the apex's foot `apex + h n`, the cone
/// `|p|² = K (p·z)²`, `K = 1 / cos² α`, is
/// `t² + λ (s - s0)² = R` with `λ = 1 - K g²`, `g = e1·z`,
/// `s0 = K h c g / λ` and `R = λ s0² - h² (1 - K c²)`, `c = n·z`.
fn cone_ellipse(n: Vector3, z: Vector3, apex: Point3, h: f64, ca: f64) -> Option<Ellipse> {
    let c = n.dot(z);
    let along = z - n * c;
    let g = along.length();
    let e1 = along / g;
    let e2 = n.cross(e1);
    let k = 1.0 / (ca * ca);
    let lambda = 1.0 - k * g * g;
    if lambda <= 0.0 {
        return None;
    }
    let s0 = k * h * c * g / lambda;
    let r = lambda * s0 * s0 - h * h * (1.0 - k * c * c);
    // On this nappe: the centre above the apex.
    if r <= 0.0 || h * c + s0 * g <= 0.0 {
        return None;
    }
    let (a1, a2) = (math::sqrt(r / lambda), math::sqrt(r));
    let centre = apex + n * h + e1 * s0;
    if !in_size_box(centre) || a1.max(a2) > crate::tol::SIZE_BOX_HALF {
        return None;
    }
    let (x, major, minor) = if a1 >= a2 { (e1, a1, a2) } else { (e2, a2, a1) };
    Ellipse::new(Frame::new(centre, n, x).ok()?, major, minor).ok()
}

/// An open plane–cone section, `P(u) = apex + d(u) h / (n·d(u))`.
struct Conic {
    apex: Point3,
    frame: Frame,
    sa: f64,
    ca: f64,
    n: Vector3,
    h: f64,
}

/// The region's six walls as functions of an open section's angle: the
/// section's point `P(u)` is on the inner side of a wall where
/// `a + b cos u + c sin u` isn't negative. `P(u) - apex = d(u) h / (n·d(u))`
/// and `n·d(u)` has the sign of `h` wherever the section runs, so the
/// distance inside a wall times `|n·d(u)|` has that form.
struct Walls([[Interval; 3]; 6]);

/// The most parts of a section's angle [`Walls::find`] judges over one
/// section: a stretch takes tens.
const WALL_PARTS: usize = 1 << 13;

impl Walls {
    fn new(s: &Conic, region: &Box3) -> Self {
        let p = Interval::point;
        let coords = |v: Vector3| [v.x, v.y, v.z];
        let (x, y, z) = (s.frame.x().get(), s.frame.y().get(), s.frame.z().get());
        // The direction's coordinates, and its component along the normal,
        // each over 1, cos u and sin u.
        let (x, y, z, n) = (coords(x), coords(y), coords(z), coords(s.n));
        let dir: [[Interval; 3]; 3] =
            core::array::from_fn(|i| [p(z[i]) * p(s.ca), p(x[i]) * p(s.sa), p(y[i]) * p(s.sa)]);
        let den: [Interval; 3] = core::array::from_fn(|k| {
            dir[0][k] * p(n[0]) + dir[1][k] * p(n[1]) + dir[2][k] * p(n[2])
        });
        let apex = [s.apex.x, s.apex.y, s.apex.z];
        // Nothing lies past the size box: a hair inside its walls, so a
        // section leaving the region there is told from one coming back.
        let most = SIZE_BOX_HALF - LINEAR_RESOLUTION;
        let (lo, hi) = (region.min(), region.max());
        let lo = [lo.x, lo.y, lo.z].map(|v| v.max(-most));
        let hi = [hi.x, hi.y, hi.z].map(|v| v.min(most));
        Self(core::array::from_fn(|w| {
            let i = w / 2;
            let (wall, inward) = if w % 2 == 0 {
                (lo[i], 1.0)
            } else {
                (hi[i], -1.0)
            };
            let sign = p(inward * s.h.signum());
            core::array::from_fn(|k| sign * (p(s.h) * dir[i][k] + (p(apex[i]) - p(wall)) * den[k]))
        }))
    }

    /// Whether the section over `[a, b]` is certified past one wall: the
    /// form at the middle, and its slope over the whole.
    fn past(&self, [a, b]: [f64; 2]) -> bool {
        let Some(whole) = Interval::new(a, b) else {
            return false;
        };
        let mid = Interval::point(a + (b - a) / 2.0);
        let off = whole - mid;
        let (cm, sm) = (mid.cos(), mid.sin());
        let (cw, sw) = (whole.cos(), whole.sin());
        self.0
            .iter()
            .any(|&[k, c, s]| (k + c * cm + s * sm + (s * cw - c * sw) * off).hi() < 0.0)
    }

    /// An angle in `range` where the section is in the region (`inside`),
    /// or `Some(None)` once it is proven to have none: parts certified
    /// past a wall are left out, the rest halved. `None` where rounding or
    /// the budget leaves a part undecided.
    fn find(
        &self,
        range: [f64; 2],
        inside: &dyn Fn(f64) -> bool,
        budget: &mut usize,
    ) -> Option<Option<f64>> {
        let mut stack = vec![range];
        while let Some([a, b]) = stack.pop() {
            *budget = budget.checked_sub(1)?;
            if self.past([a, b]) {
                continue;
            }
            let m = a + (b - a) / 2.0;
            if inside(m) {
                return Some(Some(m));
            }
            if m <= a || m >= b {
                return None;
            }
            stack.push([m, b]);
            stack.push([a, m]);
        }
        Some(None)
    }
}

/// Samples along an open section when cutting it to the region.
const RUN_SAMPLES: usize = 1024;

/// The most pieces an open section's NURBS may be halved into before it
/// is given up.
const MAX_HALVINGS: usize = 256;

impl Conic {
    /// `d` at a point `(cx, cy)` of the plane of the unit circle (affine,
    /// so it holds off the circle too).
    fn dir(&self, cx: f64, cy: f64) -> Vector3 {
        self.frame.z().get() * self.ca
            + (self.frame.x().get() * cx + self.frame.y().get() * cy) * self.sa
    }

    fn point(&self, u: f64) -> Point3 {
        let (s, c) = math::sin_cos(u);
        let d = self.dir(c, s);
        self.apex + d * (self.h / self.n.dot(d))
    }

    /// The stretches of `(u0, u1)` (open: the curve runs to infinity at
    /// its ends) where the curve is in the region, each widened by a
    /// sample and kept inside the size box.
    ///
    /// The samples find the stretches a step long or more. Near its
    /// asymptotes a step of the angle is a long way along the curve (a
    /// tenth of a cone's radius near its rim), so a small region's whole
    /// stretch can lie between two samples (#2344: a 2 mm box's cut into a
    /// 100 mm cone came back as no curve at all). So what the samples leave
    /// out is proven off the region ([`Walls::find`]), and a stretch found
    /// there is kept, marked (see [`Raw::unsampled`]). `None` where neither
    /// can be done.
    fn runs(&self, [u0, u1]: [f64; 2], out: &Out) -> Option<Vec<([f64; 2], bool)>> {
        let step = (u1 - u0) / RUN_SAMPLES as f64;
        let at = |k: usize| u0 + step * (k as f64 + 0.5);
        let inside: Vec<bool> = (0..RUN_SAMPLES)
            .map(|k| out.inside(self.point(at(k))))
            .collect();
        let mut runs = Vec::new();
        let mut k = 0;
        while k < RUN_SAMPLES {
            if !inside[k] {
                k += 1;
                continue;
            }
            let first = k;
            while k < RUN_SAMPLES && inside[k] {
                k += 1;
            }
            // Widened by a step, but never past the range's ends: there
            // the section runs off to infinity and beyond them it is on
            // the other nappe.
            let (a, b) = (at(first), at(k - 1));
            runs.push((
                [
                    self.widen(a, (u0 - a).max(-step), out),
                    self.widen(b, (u1 - b).min(step), out),
                ],
                false,
            ));
        }
        let walls = Walls::new(self, &out.within);
        let mut budget = WALL_PARTS;
        let mut i = 0;
        // Runs before `i` and what lies before them are settled.
        while i <= runs.len() {
            let from = if i == 0 { u0 } else { runs[i - 1].0[1] };
            let to = runs.get(i).map_or(u1, |r| r.0[0]);
            if from >= to {
                i += 1;
                continue;
            }
            let inside = |u: f64| {
                let p = self.point(u);
                out.inside(p) && in_size_box(p)
            };
            let Some(u) = walls.find([from, to], &inside, &mut budget)? else {
                i += 1;
                continue;
            };
            let (mut lo, mut hi) = (
                self.widen(u, (u0 - u).max(-step), out),
                self.widen(u, (u1 - u).min(step), out),
            );
            // Reaching a run beside it, it is that run's.
            if i < runs.len() && hi >= to {
                hi = runs.remove(i).0[1];
            }
            if i > 0 && lo <= from {
                i -= 1;
                lo = runs.remove(i).0[0];
            }
            runs.insert(i, ([lo, hi], true));
        }
        Some(runs)
    }

    /// `u + step`, from a point `u` in the region, or where the curve
    /// between leaves the region inside the size box. Near an asymptote
    /// the curve can run from the region past the size box within one
    /// halving of the step, so the place is found by bisection: halving
    /// alone could stop at a point still in the region, and the stretch
    /// out to the region's edge would be lost.
    fn widen(&self, u: f64, step: f64, out: &Out) -> f64 {
        if in_size_box(self.point(u + step)) {
            return u + step;
        }
        // `lo` is in the region, `hi` past the size box.
        let (mut lo, mut hi) = (0.0, step);
        for _ in 0..100 {
            let m = (lo + hi) / 2.0;
            if m == lo || m == hi {
                break;
            }
            let p = self.point(u + m);
            if !in_size_box(p) {
                hi = m;
            } else if out.inside(p) {
                lo = m;
            } else {
                return u + m;
            }
        }
        u + lo
    }

    /// The curve over `[u0, u1]` as a rational quadratic NURBS whose knots
    /// are the angles where its pieces meet: each piece is the image of a
    /// circular arc in the half-angle form, through the map
    /// `c -> apex + d(c) h / (n·d(c))`, which is projective in `c`, so it
    /// keeps the form exact. Pieces are halved until every weight is
    /// positive and every control point is in the size box.
    fn nurbs(&self, [u0, u1]: [f64; 2]) -> Option<NurbsCurve> {
        let count = ((u1 - u0) / FRAC_PI_4).ceil().max(1.0) as usize;
        let mut breaks: Vec<f64> = (0..=count)
            .map(|i| u0 + (u1 - u0) * i as f64 / count as f64)
            .collect();
        breaks[count] = u1;
        let sign = self.h.signum();
        // Near an asymptote the pieces must shrink with their distance from
        // it, so a section close to the apex takes many halvings.
        for _ in 0..MAX_HALVINGS {
            let mut points = Vec::new();
            let mut weights = Vec::new();
            let mut bad = None;
            for (i, w) in breaks.windows(2).enumerate() {
                let (a, b) = (w[0], w[1]);
                let half = (b - a) / 2.0;
                let mid = a + half;
                let (cw, mw) = (math::cos(half), 1.0);
                let (sa_, ca_) = math::sin_cos(a);
                let (sm, cm) = math::sin_cos(mid);
                let (sb, cb) = math::sin_cos(b);
                let ctl = [(ca_, sa_, mw), (cm / cw, sm / cw, cw), (cb, sb, mw)];
                for (k, &(cx, cy, wk)) in ctl.iter().enumerate() {
                    if i > 0 && k == 0 {
                        continue;
                    }
                    let d = self.dir(cx, cy);
                    let den = self.n.dot(d);
                    let weight = den * wk * sign;
                    let p = self.apex + d * (self.h / den);
                    if weight <= 0.0 || !in_size_box(p) {
                        bad = Some(i);
                    }
                    points.push(p);
                    weights.push(weight);
                }
            }
            match bad {
                Some(i) => {
                    let m = (breaks[i] + breaks[i + 1]) / 2.0;
                    breaks.insert(i + 1, m);
                }
                None => {
                    let mut mults = vec![2; breaks.len()];
                    mults[0] = 3;
                    *mults.last_mut()? = 3;
                    let knots = KnotVector::clamped(2, &breaks, &mults).ok()?;
                    return NurbsCurve::new(knots, points, Some(weights)).ok();
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::super::Failure;
    use super::super::ss::{Branch, SurfaceHit, surface_surface};
    use super::*;
    use crate::geom::{Cylinder, Plane, Sphere, Torus};

    fn region() -> Box3 {
        Box3::new(
            Point3::new(-10.0, -10.0, -10.0),
            Point3::new(10.0, 10.0, 10.0),
        )
    }

    fn frame(o: (f64, f64, f64), z: (f64, f64, f64)) -> Frame {
        Frame::new(
            Point3::new(o.0, o.1, o.2),
            Vector3::new(z.0, z.1, z.2),
            Vector3::new(1.0, 0.2, 0.1),
        )
        .unwrap()
    }

    fn plane(o: (f64, f64, f64), z: (f64, f64, f64)) -> Surface {
        Surface::Plane(Plane::new(frame(o, z)))
    }

    fn cylinder(o: (f64, f64, f64), z: (f64, f64, f64), r: f64) -> Surface {
        Surface::Cylinder(Cylinder::new(frame(o, z), r).unwrap())
    }

    fn cone(o: (f64, f64, f64), z: (f64, f64, f64), r: f64, a: f64) -> Surface {
        Surface::Cone(Cone::new(frame(o, z), r, a).unwrap())
    }

    fn sphere(o: (f64, f64, f64), r: f64) -> Surface {
        Surface::Sphere(Sphere::new(frame(o, (0.0, 0.0, 1.0)), r).unwrap())
    }

    fn torus(o: (f64, f64, f64), z: (f64, f64, f64), big: f64, small: f64) -> Surface {
        Surface::Torus(Torus::new(frame(o, z), big, small).unwrap())
    }

    /// The branches and points, after checking that every branch lies on
    /// both surfaces and inside its tolerance.
    fn meet(a: &Surface, b: &Surface) -> (Vec<Branch>, Vec<Point3>) {
        let hit = surface_surface(a, b, &region()).unwrap();
        let SurfaceHit::Meet { branches, points } = hit else {
            panic!("coincident")
        };
        for br in &branches {
            for k in 0..=64 {
                let t = br.range[0] + (br.range[1] - br.range[0]) * f64::from(k) / 64.0;
                let p = br.curve.point(t);
                for s in [a, b] {
                    assert!(
                        s.distance(p) <= br.tolerance,
                        "{br:?} off {s:?} by {}",
                        s.distance(p)
                    );
                }
            }
        }
        for &p in &points {
            assert!(a.distance(p) <= 1e-8 && b.distance(p) <= 1e-8);
        }
        // The same curves either way round (lines may run the other way).
        let SurfaceHit::Meet {
            branches: back,
            points: back_points,
        } = surface_surface(b, a, &region()).unwrap()
        else {
            panic!("coincident one way only")
        };
        assert_eq!(kinds(&back), kinds(&branches));
        assert_eq!(back_points.len(), points.len());
        (branches, points)
    }

    fn kinds(b: &[Branch]) -> Vec<(&'static str, bool)> {
        b.iter()
            .map(|b| {
                let k = match b.curve {
                    Curve::Line(_) => "line",
                    Curve::Circle(_) => "circle",
                    Curve::Ellipse(_) => "ellipse",
                    _ => "nurbs",
                };
                (k, b.tangent)
            })
            .collect()
    }

    /// #2414: a closed curve round a region is left out only when all of
    /// it is proven clear of it, and one that enters by a hair, or passes
    /// within the touch rule's reach of it, never is.
    #[test]
    fn a_curve_round_a_region_that_never_enters_it_is_left_out() {
        let f = frame((0.3, -0.2, 0.1), (0.2, -0.5, 1.0));
        let round = |a: f64, b: f64| match a == b {
            true => Curve::Circle(Circle::new(f, a).unwrap()),
            false => Curve::Ellipse(Ellipse::new(f, a, b).unwrap()),
        };
        for (a, b) in [(7.0, 7.0), (7.0, 5.0), (7.0, 0.8), (0.02, 0.01)] {
            let c = round(a, b);
            for k in 0..64 {
                let t = TAU * f64::from(k) / 64.0;
                let p = c.point(t);
                let size = 0.01 * a;
                // A small box with the curve through its middle, its
                // corner, and its side.
                for d in [0.0, size] {
                    let o = p + Vector3::new(d, -d, d);
                    let bx = Box3::new(o, o).grow(size);
                    assert!(may_enter(&c, &bx), "{a} {b} {k} {d}");
                }
                // Moved in towards the middle, well off the curve.
                let o = p.lerp(f.origin(), 0.5);
                let bx = Box3::new(o, o).grow(1e-3 * b);
                assert!(!may_enter(&c, &bx), "{a} {b} {k}");
                let mut out = Out::new(&bx);
                assert!(c.bounds([0.0, TAU]).intersects(&bx));
                out.closed(c.clone(), false, 0.0);
                assert!(out.branches.is_empty(), "{a} {b} {k}");
            }
            // 1e-6 off the region's side, inside the touch rule's reach.
            let e = c.point(0.0);
            let e = e + Vector3::new(1e-6, 0.0, 0.0);
            let mut out = Out::new(&Box3::new(e, e).grow(1e-9));
            out.closed(c.clone(), false, 0.0);
            assert_eq!(out.branches.len(), 1, "{a} {b}");
        }
    }

    #[test]
    fn planes() {
        let (b, _) = meet(
            &plane((0.0, 0.0, 1.0), (0.0, 0.0, 1.0)),
            &plane((2.0, 0.0, 0.0), (1.0, 0.0, 0.3)),
        );
        assert_eq!(kinds(&b), [("line", false)]);
        let (b, _) = meet(
            &plane((0.0, 0.0, 1.0), (0.0, 0.0, 1.0)),
            &plane((0.0, 0.0, 2.0), (0.0, 0.0, 1.0)),
        );
        assert!(b.is_empty());
        assert_eq!(
            surface_surface(
                &plane((0.0, 0.0, 1.0), (0.0, 0.0, 1.0)),
                &plane((3.0, 1.0, 1.0), (0.0, 0.0, -1.0)),
                &region()
            ),
            Ok(SurfaceHit::Coincident { same: false })
        );
    }

    /// Issue #436: a chip's 5 µm edge round, turned onto its board by a
    /// pose written in single precision, its axis 4.37e-8 rad off the
    /// board's plane and its side 1.3e-11 m off it where the region
    /// starts (the numbers a NUCLEO board's 0402 resistor gave). Over the
    /// round's length it keeps within resolution of the plane: a tangent
    /// line, not a hairpin of an ellipse 114 m long. Over a region where
    /// the axis leaves the plane by more than resolution, the section is
    /// what it was.
    #[test]
    fn a_round_tilted_by_single_precision_touches_its_plane() {
        let board = plane((0.0, 0.0, 0.0), (0.0, 0.0, 1.0));
        let round = cylinder(
            (0.0, 0.0, 5e-6 + 1.3e-11),
            (0.0, 1.0, -4.371140912996e-08),
            5e-6,
        );
        let near = Box3::new(
            Point3::new(-1e-5, 0.0, -1e-8),
            Point3::new(1e-5, 6e-4, 2e-5),
        );
        let SurfaceHit::Meet { branches, .. } = surface_surface(&board, &round, &near).unwrap()
        else {
            panic!("coincident")
        };
        assert_eq!(kinds(&branches), [("line", true)]);
        assert!(branches[0].tolerance <= 2.0 * LINEAR_RESOLUTION);
        let far = Box3::new(Point3::new(-1e-5, 0.0, -1e-6), Point3::new(1e-5, 0.5, 2e-5));
        let SurfaceHit::Meet { branches, .. } = surface_surface(&board, &round, &far).unwrap()
        else {
            panic!("coincident")
        };
        assert!(branches.iter().all(|b| !matches!(b.curve, Curve::Line(_))));
    }

    #[test]
    fn plane_and_cylinder() {
        let c = cylinder((0.0, 0.0, 0.0), (0.0, 0.0, 1.0), 2.0);
        let (b, _) = meet(&plane((0.0, 0.0, 1.0), (0.0, 0.0, 1.0)), &c);
        assert_eq!(kinds(&b), [("circle", false)]);
        let (b, _) = meet(&plane((0.0, 0.0, 1.0), (0.0, 0.5, 1.0)), &c);
        assert_eq!(kinds(&b), [("ellipse", false)]);
        let (b, _) = meet(&plane((1.0, 0.0, 0.0), (1.0, 0.0, 0.0)), &c);
        assert_eq!(kinds(&b), [("line", false), ("line", false)]);
        let (b, _) = meet(&plane((2.0 + 0.5e-8, 0.0, 0.0), (1.0, 0.0, 0.0)), &c);
        assert_eq!(kinds(&b), [("line", true)]);
        let (b, _) = meet(&plane((2.1, 0.0, 0.0), (1.0, 0.0, 0.0)), &c);
        assert!(b.is_empty());
    }

    #[test]
    fn a_plane_nearly_along_the_axis_cuts_the_region_out_of_its_ellipse() {
        // The ellipse is centred 1000 m up the axis, outside the size
        // box; in the region it is two stretches from bottom to top.
        let c = cylinder((0.0, 0.0, 0.0), (0.0, 0.0, 1.0), 2.0);
        let (b, _) = meet(&plane((1.0, 0.0, 0.0), (1.0, 0.0, 1e-3)), &c);
        assert_eq!(kinds(&b), [("nurbs", false), ("nurbs", false)]);
        for br in &b {
            let ends = br.range.map(|t| br.curve.point(t));
            let mut zs = ends.map(|p| p.z);
            zs.sort_by(f64::total_cmp);
            assert!(
                (zs[0] + 10.0).abs() < 1e-6 && (zs[1] - 10.0).abs() < 1e-6,
                "{ends:?}"
            );
            assert!(ends.iter().all(|p| (p.y.abs() - 3f64.sqrt()).abs() < 0.05));
        }
    }

    #[test]
    fn plane_and_cone() {
        let k = cone((0.0, 0.0, 0.0), (0.0, 0.0, 1.0), 1.0, FRAC_PI_4 / 1.5);
        let section = |o, z| kinds(&meet(&plane(o, z), &k).0);
        assert_eq!(
            section((0.0, 0.0, 2.0), (0.0, 0.0, 1.0)),
            [("circle", false)]
        );
        assert_eq!(
            section((0.0, 0.0, 2.0), (0.0, 0.3, 1.0)),
            [("ellipse", false)]
        );
        // Steeper than the cone's side: a hyperbola's branch on this nappe.
        assert_eq!(
            section((0.0, 0.0, 2.0), (0.0, 1.0, 0.2)),
            [("nurbs", false)]
        );
        // As steep as the side: a parabola.
        let alpha = FRAC_PI_4 / 1.5;
        let (s, c) = math::sin_cos(alpha);
        assert_eq!(section((0.0, 0.0, 2.0), (0.0, c, -s)), [("nurbs", false)]);
        // Below the apex, nothing; the plane through the apex across the
        // axis touches it there.
        assert!(section((0.0, 0.0, -9.0), (0.0, 0.2, 1.0)).is_empty());
        let apex_v = -1.0 / math::tan(alpha);
        let (b, p) = meet(&plane((0.0, 0.0, apex_v), (0.0, 0.2, 1.0)), &k);
        assert!(b.is_empty() && p.len() == 1);
        // Through the apex and steeper: two rulings.
        assert_eq!(
            section((0.0, 0.0, apex_v), (0.0, 1.0, 0.1)),
            [("line", false), ("line", false)]
        );
    }

    #[test]
    fn a_plane_just_off_the_apex_cuts_a_whole_hyperbola() {
        // Steeper than the side and 4 mm from the apex: the branch runs
        // out to its asymptotes, nearly two rulings, and still comes back
        // whole (property-test case: it was once dropped).
        let k = cone((0.0, 0.0, 0.0), (0.0, 0.0, 1.0), 1.0, 0.8);
        let apex_v = -1.0 / math::tan(0.8);
        let (b, _) = meet(&plane((0.0, 0.0, apex_v - 0.004), (0.0, 1.0, 0.3)), &k);
        assert_eq!(kinds(&b), [("nurbs", false)]);
        let br = &b[0];
        // It runs up both rulings it nearly is, out to the region's edge.
        let apex = Point3::new(0.0, 0.0, apex_v);
        let far = [br.range[0], br.range[1]].map(|t| br.curve.point(t));
        assert!(far.iter().all(|p| p.distance(apex) > 2.0), "{far:?}");
        assert!(far[0].x * far[1].x < 0.0, "{far:?}");
    }

    #[test]
    fn a_section_leaving_the_region_near_its_asymptotes_reaches_its_edge() {
        // Issue #83: both ends of this hyperbola's branch run from the
        // region past the size box between two samples, and were cut off
        // at the last point inside the region, well short of its edge.
        let k = Surface::Cone(
            Cone::new(
                Frame::new(
                    Point3::new(1.300359150670767, -0.999426280633521, 0.3169023804174567),
                    Vector3::new(0.7098371937016634, 0.6453026276142131, 0.2823396487069071),
                    Vector3::new(
                        -0.2089149934758285,
                        -0.18992156995174145,
                        0.9593145067015615,
                    ),
                )
                .unwrap(),
                1.4311496567037358,
                0.7546077875651969,
            )
            .unwrap(),
        );
        let p = Surface::Plane(Plane::new(
            Frame::new(
                Point3::new(1.2401609189828136, 1.8753245513674017, 1.4035241060352492),
                Vector3::new(
                    -0.6244782213249651,
                    -0.13784259638188215,
                    0.7687823942530875,
                ),
                Vector3::new(
                    -0.08690932297520886,
                    0.9904541476629303,
                    0.10699229391544654,
                ),
            )
            .unwrap(),
        ));
        let edge = 20.0;
        let region = Box3::new(
            Point3::new(-edge, -edge, -edge),
            Point3::new(edge, edge, edge),
        );
        let SurfaceHit::Meet { branches, .. } = surface_surface(&k, &p, &region).unwrap() else {
            panic!("coincident")
        };
        assert_eq!(branches.len(), 1);
        let br = &branches[0];
        for t in br.range {
            let q = br.curve.point(t);
            let reach = q.x.abs().max(q.y.abs()).max(q.z.abs());
            assert!(reach >= edge, "{q:?}");
        }
    }

    #[test]
    fn coaxial_pairs_meet_in_circles() {
        let z = (0.0, 0.0, 1.0);
        let sp = sphere((0.0, 0.0, 1.0), 2.0);
        assert_eq!(
            kinds(&meet(&plane((0.0, 0.0, 2.0), (0.3, 0.1, 1.0)), &sp).0),
            [("circle", false)]
        );
        let (b, p) = meet(&plane((0.0, 0.0, 3.0), z), &sp);
        assert!(b.is_empty() && p.len() == 1);
        assert_eq!(
            kinds(&meet(&cylinder((0.0, 0.0, 0.0), z, 1.0), &sp).0),
            [("circle", false), ("circle", false)]
        );
        assert_eq!(
            kinds(
                &meet(
                    &cone((0.0, 0.0, 0.0), z, 1.0, 0.7),
                    &torus((0.0, 0.0, 1.0), (0.0, 0.0, -1.0), 3.0, 1.0)
                )
                .0
            )
            .len(),
            2
        );
        assert_eq!(
            kinds(&meet(&sphere((0.0, 0.0, 0.0), 2.0), &sphere((1.0, 1.0, 0.0), 2.0)).0),
            [("circle", false)]
        );
        let (b, p) = meet(&sphere((0.0, 0.0, 0.0), 1.0), &sphere((3.0, 0.0, 0.0), 2.0));
        assert!(b.is_empty() && p.len() == 1);
        // A cylinder tangent inside a torus's hole.
        assert_eq!(
            kinds(
                &meet(
                    &cylinder((0.0, 0.0, 0.0), z, 2.0),
                    &torus((0.0, 0.0, 0.0), z, 3.0, 1.0)
                )
                .0
            ),
            [("circle", true)]
        );
    }

    #[test]
    fn cylinders() {
        let z = (0.0, 0.0, 1.0);
        let a = cylinder((0.0, 0.0, 0.0), z, 1.0);
        assert_eq!(
            kinds(&meet(&a, &cylinder((1.5, 0.0, 0.0), z, 1.0)).0),
            [("line", false), ("line", false)]
        );
        assert_eq!(
            kinds(&meet(&a, &cylinder((2.0, 0.0, 0.0), z, 1.0)).0),
            [("line", true)]
        );
        // Equal radii, axes crossing at right angles: the Steinmetz pair.
        assert_eq!(
            kinds(&meet(&a, &cylinder((0.0, 0.0, 0.0), (1.0, 0.0, 0.0), 1.0)).0),
            [("ellipse", false), ("ellipse", false)]
        );
        // Unequal radii have no closed form: traced, two loops.
        assert_eq!(
            kinds(&meet(&a, &cylinder((0.0, 0.0, 0.0), (1.0, 0.0, 0.0), 0.5)).0),
            [("nurbs", false), ("nurbs", false)]
        );
    }

    #[test]
    fn a_plane_through_a_torus_axis_and_cones_sharing_an_apex() {
        let t = torus((0.0, 0.0, 0.0), (0.0, 0.0, 1.0), 3.0, 1.0);
        assert_eq!(
            kinds(&meet(&plane((0.0, 0.0, 0.0), (1.0, 1.0, 0.0)), &t).0),
            [("circle", false), ("circle", false)]
        );
        // Cones with one apex, (0, 0, -1), and axes 45° apart: two rulings.
        let a = cone((0.0, 0.0, 0.0), (0.0, 0.0, 1.0), 1.0, FRAC_PI_4);
        let axis = Vector3::new(1.0, 0.0, 1.0).normalize().unwrap().get();
        let o = Point3::new(0.0, 0.0, -1.0) + axis;
        let shared = cone((o.x, o.y, o.z), (1.0, 0.0, 1.0), 1.0, FRAC_PI_4);
        assert_eq!(
            kinds(&meet(&a, &shared).0),
            [("line", false), ("line", false)]
        );
    }

    #[test]
    fn a_cylinder_continuing_a_torus_tube_has_a_closed_form() {
        // Radii 3 and 1 about z; the cylinder of radius 1 along the
        // tangent at (3, 0, 0).
        let t = torus((0.0, 0.0, 0.0), (0.0, 0.0, 1.0), 3.0, 1.0);
        let c = cylinder((3.0, 0.0, 0.0), (0.0, 1.0, 0.0), 1.0);
        // Not a pair `exact` takes: only the fallback does (plan 20.B).
        assert!(matches!(exact(&c, &t, &region()), Exact::None));
        for (a, b) in [(&c, &t), (&t, &c)] {
            let (raws, points) = tube(a, b, &region()).expect("a tube contact");
            assert!(points.is_empty());
            let got: Vec<(bool, bool)> = raws
                .iter()
                .map(|r| (matches!(r.curve, Curve::Circle(_)), r.tangent))
                .collect();
            assert_eq!(got, [(true, true), (false, false)]);
            for r in &raws {
                for k in 0..=512 {
                    let s = r.range[0] + (r.range[1] - r.range[0]) * f64::from(k) / 512.0;
                    let q = r.curve.point(s);
                    for surf in [&c, &t] {
                        assert!(
                            surf.distance(q) <= 1e-8,
                            "{q:?} off by {}",
                            surf.distance(q)
                        );
                    }
                }
            }
            // The loop reaches 2√(Rr) = 2√3 along the axis, each way.
            let ys: Vec<f64> = (0..=1024)
                .map(|k| raws[1].curve.point(TAU * f64::from(k) / 1024.0).y)
                .collect();
            let hi = ys.iter().copied().fold(f64::MIN, f64::max);
            let lo = ys.iter().copied().fold(f64::MAX, f64::min);
            assert!((hi - 2.0 * math::sqrt(3.0)).abs() < 1e-4, "{hi}");
            assert!((lo + 2.0 * math::sqrt(3.0)).abs() < 1e-4, "{lo}");
        }
        // A cylinder a resolution too wide, or its axis off the tangent,
        // is no tube contact.
        let wide = cylinder((3.0, 0.0, 0.0), (0.0, 1.0, 0.0), 1.0 + 1e-6);
        assert!(tube(&wide, &t, &region()).is_none());
        let off = cylinder((3.0 + 1e-6, 0.0, 0.0), (0.0, 1.0, 0.0), 1.0);
        assert!(tube(&off, &t, &region()).is_none());
        let tilted = cylinder((3.0, 0.0, 0.0), (0.0, 1.0, 1e-6), 1.0);
        assert!(tube(&tilted, &t, &region()).is_none());
    }

    #[test]
    fn a_tube_contact_is_found_once_the_trace_fails() {
        let t = torus((0.0, 0.0, 0.0), (0.0, 0.0, 1.0), 3.0, 1.0);
        let c = cylinder((3.0, 0.0, 0.0), (0.0, 1.0, 0.0), 1.0);
        // Through the public intersector: the tangent circle and the
        // loop, each on both surfaces within its tolerance, either way
        // round (`meet` checks both).
        let (branches, _) = meet(&c, &t);
        assert_eq!(kinds(&branches), [("circle", true), ("nurbs", false)]);
        for b in &branches {
            assert!(b.tolerance <= 1e-7, "{}", b.tolerance);
        }
    }

    /// Plan 22.D: the ruled form is tried only where a trace's fit fails.
    /// A pair that traces and fits (crossing cylinders of unequal radii,
    /// as in `cylinders`) never reaches it, and its result is the trace's.
    #[test]
    fn a_pair_that_traces_never_tries_the_ruled_form() {
        let a = cylinder((0.0, 0.0, 0.0), (0.0, 0.0, 1.0), 1.0);
        let b = cylinder((0.0, 0.0, 0.0), (1.0, 0.0, 0.0), 0.5);
        RULED_TRIED.with(|n| n.set(0));
        let (branches, _) = meet(&a, &b);
        assert_eq!(kinds(&branches), [("nurbs", false), ("nurbs", false)]);
        assert_eq!(RULED_TRIED.with(|n| n.get()), 0);
    }

    #[test]
    fn zz_search() {
        let old = [(0.03997378512510262, 0.2083099176328494, 0.11155690126174012, 0.0, (-0.06688168831964553, 1.0, -0.09095731954698788)),
            (0.1494292570451618, 0.1205958919920377, 0.2918175410011643, -1.4598346116141462e-7, (-0.07226776152543693, 1.0, -0.026671110624478467)),
            (0.0, 0.029670074142890857, 0.18184593127466941, -5.496106689363508e-7, (-0.09825026828096414, 1.0, -0.2542895544595207))];
        let next = std::sync::atomic::AtomicUsize::new(0);
        let start = std::time::Instant::now();
        std::thread::scope(|s| { for _ in 0..4 { s.spawn(|| loop {
            let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if start.elapsed().as_secs() > 900 || i >= 5804 { break }
            let mut x = i as u64 * 7919 + 7;
            let mut f = |a: f64, b: f64| { x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); a + (b - a) * ((x >> 11) as f64 / (1u64 << 53) as f64) };
            for _ in 0..4 { f(0.0, 1.0); }
            let half = if i % 3 == 0 { 0.0 } else { f(0.02, 0.3) };
            let (r, h) = (f(0.02, 0.3), f(-0.5, 0.5));
            let gap = if i % 2 == 0 { 0.0 } else { -10f64.powf(f(-8.0, -5.5)) };
            let lean = 10f64.powf(f(-6.0, -2.0)) * if f(0.0, 1.0) < 0.5 { -1.0 } else { 1.0 }; let dir = (if i % 4 < 3 { lean } else { f(-0.1, 0.1) }, 1.0, f(-0.3, 0.3));
            let (half, r, h, gap, dir) = if i < 3 { old[i] } else { (half, r, h, gap, dir) };
            let other = if half == 0.0 { cylinder((0.0, 0.0, 0.0), (0.0, 0.0, 1.0), 1.0) } else { cone((0.0, 0.0, 0.0), (0.0, 0.0, 1.0), 1.0, half) };
            let wall = 1.0 + h * math::tan(half);
            let pin = cylinder((wall + (r + gap), 0.0, h), dir, r);
            RULED_TRIED.with(|n| n.set(0));
            let hit = surface_surface(&pin, &other, &region());
            if RULED_TRIED.with(|n| n.get()) > 0 || i < 3 {
                let shape = match &hit { Ok(SurfaceHit::Meet { branches, points }) => format!("{} {} {:?}", branches.len(), points.len(), branches.iter().map(|b| b.tangent).collect::<Vec<_>>()), o => format!("{o:?}").chars().take(40).collect() };
                println!("FOUND {i} tried {} {shape} ({half:?}, {r:?}, {h:?}, {gap:?}, {dir:?})", RULED_TRIED.with(|n| n.get()));
            }
        }); } });
        println!("ran {}", next.load(std::sync::atomic::Ordering::Relaxed));
    }
    /// Plan 22.D: small cylinders grazing a cone, or a cylinder, from
    /// outside, whose traces certify but whose fits don't (three of the
    /// seven a seeded search over 3,000 grazes found; none failed its
    /// trace). Once the fit fails the ruled form answers: one loop, on
    /// both surfaces within its tolerance (`meet` checks it).
    #[test]
    fn a_graze_whose_fit_fails_meets_in_closed_form() {
        for (half, r, h, gap, dir) in [
            (
                0.03997378512510262,
                0.2083099176328494,
                0.11155690126174012,
                0.0,
                (-0.06688168831964553, 1.0, -0.09095731954698788),
            ),
            (
                0.1494292570451618,
                0.1205958919920377,
                0.2918175410011643,
                -1.4598346116141462e-7,
                (-0.07226776152543693, 1.0, -0.026671110624478467),
            ),
            (
                0.0,
                0.029670074142890857,
                0.18184593127466941,
                -5.496106689363508e-7,
                (-0.09825026828096414, 1.0, -0.2542895544595207),
            ),
        ] {
            let other = if half == 0.0 {
                cylinder((0.0, 0.0, 0.0), (0.0, 0.0, 1.0), 1.0)
            } else {
                cone((0.0, 0.0, 0.0), (0.0, 0.0, 1.0), 1.0, half)
            };
            let wall = 1.0 + h * math::tan(half);
            let pin = cylinder((wall + (r + gap), 0.0, h), dir, r);
            RULED_TRIED.with(|n| n.set(0));
            let (branches, points) = meet(&pin, &other);
            assert!(RULED_TRIED.with(|n| n.get()) > 0, "{half} {r}");
            assert_eq!((branches.len(), points.len()), (1, 0), "{half} {r}");
            assert!(!branches[0].tangent);
            // In a re-trim rung's first build the fit's failure stands,
            // and the form is never tried.
            RULED_TRIED.with(|n| n.set(0));
            // unmetered: a unit test.
            let m = crate::work::Meter::free();
            let met = m.first_build(|| super::super::ss::meet(&pin, &other, &region(), false, &m));
            assert!(matches!(met, Err(Failure::Uncertain)), "{half} {r}");
            assert_eq!(RULED_TRIED.with(|n| n.get()), 0, "never in a first build");
        }
    }

    /// Plan 22.D: one of FTC 07 AP242 #13541's other pins against its
    /// bore, as the delete meets them (census VII; the frames, radii and
    /// region printed bit for bit): the trace certifies, the fit fails,
    /// and the ruled form refuses, since one ruling is tangent to the cone
    /// while every other crosses it (a pinch, question 1153). The pair
    /// refuses `Uncertain`, as before: the form never drops a meeting.
    #[test]
    fn a_pinch_whose_fit_fails_still_refuses() {
        use crate::geom::UnitVector3;
        let unit = |x: f64, y: f64, z: f64| UnitVector3::new_unchecked(Vector3::new(x, y, z));
        let cone = Surface::Cone(
            Cone::new(
                Frame::from_axes(
                    Point3::new(-0.10794999999999999, -0.10413999999999998, -0.08255),
                    unit(0.0, -1.0, 0.0),
                    unit(0.0, 0.0, -1.0),
                )
                .unwrap(),
                0.0127,
                0.0174532925,
            )
            .unwrap(),
        );
        let pin = Surface::Cylinder(
            Cylinder::new(
                Frame::from_axes(
                    Point3::new(0.11590069239423999, -0.105664, -0.07134763062932),
                    unit(-1.0, 0.0, 0.0),
                    unit(0.0, 0.7132504491766165, 0.700909264277021),
                )
                .unwrap(),
                0.001524,
            )
            .unwrap(),
        );
        let region = Box3::new(
            Point3::new(
                -0.12274796307490853,
                -0.10718800999999999,
                -0.07287164062931999,
            ),
            Point3::new(
                -0.10746755888640734,
                -0.10441365820286337,
                -0.06982362062932,
            ),
        );
        // unmetered: a unit test.
        let m = crate::work::Meter::free();
        assert_eq!(ruled(&cone, &pin, &region, &m), Ok(None));
        RULED_TRIED.with(|n| n.set(0));
        let met = super::super::ss::meet(&cone, &pin, &region, false, &m);
        assert!(matches!(met, Err(Failure::Uncertain)), "{met:?}");
        assert!(RULED_TRIED.with(|n| n.get()) > 0, "tried at the failed fit");
    }

    /// However small the region and wherever along the section it lies,
    /// the stretch in it is found (#2344: a small box's lay between two of
    /// the angle's samples, which a step apart are centimetres apart near
    /// a cone's rim). Regions from 0.1 µm to 1 cm round points of seeded
    /// open sections, some up to 100 m out along an asymptote.
    #[test]
    fn a_small_regions_stretch_of_a_section_is_never_lost() {
        let mut seed = 1u64;
        let mut next = || {
            // SplitMix64.
            seed = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = seed;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
        };
        let mut between = |a: f64, b: f64| a + (b - a) * next();
        let mut checked = 0;
        for _ in 0..4000 {
            let axis = (between(-1.0, 1.0), between(-1.0, 1.0), between(-1.0, 1.0));
            let half = between(0.05, 1.5);
            let cone = cone((0.01, -0.02, 0.03), axis, 0.01, half);
            let Surface::Cone(c) = &cone else {
                unreachable!()
            };
            let g = *cone.frame().unwrap();
            let apex = g.origin() + g.z().get() * c.apex_v();
            // A point on the cone, and a plane through it.
            let out = math::exp(between(math::ln(1e-4), math::ln(100.0)));
            let turn = between(0.0, TAU);
            let (sa, ca) = math::sin_cos(half);
            let p = apex + (g.z().get() * ca + g.radial(turn) * sa) * out;
            let n = Vector3::new(between(-1.0, 1.0), between(-1.0, 1.0), between(-1.0, 1.0));
            let plane = Surface::Plane(crate::geom::Plane::new(
                Frame::new(p, n, Vector3::new(0.3, 0.5, 0.7)).unwrap(),
            ));
            let r = math::exp(between(math::ln(1e-7), math::ln(1e-2)));
            let region = Box3::from_point(p).grow(r);
            let Exact::Meet(raws, _) = exact(&plane, &cone, &region) else {
                panic!("given up: {plane:?} {cone:?} at {p:?}, {r:e}")
            };
            let off = raws
                .iter()
                .map(|x| x.curve.distance(p))
                .fold(f64::INFINITY, f64::min);
            assert!(
                off <= LINEAR_RESOLUTION,
                "{off:e} off: {plane:?} {cone:?}, {r:e}"
            );
            checked += usize::from(raws.iter().any(|x| matches!(x.curve, Curve::Nurbs(_))));
        }
        assert!(checked > 1000, "{checked} open sections");
    }
}
