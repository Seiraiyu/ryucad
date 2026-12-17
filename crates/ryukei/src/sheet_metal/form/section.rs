//! A sheet's section along a polyline (a form's die line): each corner
//! bent at the inner radius `r` (its two arcs `r` and `r + t` about one
//! centre), the material `t` thick on one side, closed by caps at both
//! ends. Ported from ryucad's bent base flange (`sheet_metal::section`),
//! lines only. Segment keys name what a segment is, never its size:
//! `100 + k` the drawn line `k`, `200 + k` its offset, `300 + k` and
//! `400 + k` corner `k`'s drawn and offset arcs, 1 and 2 the end and
//! start caps.
//!
//! A cheek ([`cheek`]) is the region between a section's far side and
//! the sheet's near plane: 501 its run out from the far side's end, 502
//! its wall there, 503 its run along the near plane, 504 its wall at the
//! start; the far side's segments keep their keys.

use crate::geom::{Circle2, Curve2, Frame2, Line2, Point2, Vector2};
use crate::math;
use crate::sweep::{Segment, SegmentKey};
use core::f64::consts::{PI, TAU};

/// The shortest piece a section keeps.
const SHORTEST: f64 = 10.0 * crate::tol::LINEAR_RESOLUTION;

fn unit(v: Vector2) -> Vector2 {
    let l = math::hypot(v.x, v.y);
    Vector2::new(v.x / l, v.y / l)
}

fn left(h: Vector2) -> Vector2 {
    Vector2::new(-h.y, h.x)
}

pub(super) fn line(key: u128, a: Point2, b: Point2) -> Option<Segment> {
    let l = a.distance(b);
    if l < SHORTEST {
        return None;
    }
    Some(Segment {
        key: SegmentKey(key),
        curve: Curve2::Line2(Line2::through(a, b).ok()?),
        t0: 0.0,
        t1: l,
    })
}

pub(super) fn arc(
    key: u128,
    centre: Point2,
    radius: f64,
    from: Point2,
    to: Point2,
    ccw: bool,
) -> Option<Segment> {
    let x = unit(from - centre);
    let frame = Frame2::new(centre, x, ccw).ok()?;
    let circle = Circle2::new(frame, radius).ok()?;
    let u = unit(to - centre);
    let (cross, dot) = (x.x * u.y - x.y * u.x, x.x * u.x + x.y * u.y);
    let mut a = math::atan2(if ccw { cross } else { -cross }, dot);
    if a <= 0.0 {
        a += TAU;
    }
    Some(Segment {
        key: SegmentKey(key),
        curve: Curve2::Circle2(circle),
        t0: 0.0,
        t1: a,
    })
}

/// The closed section along `pts`, the material on the left when
/// `on_left`: `None` where a corner folds back, a line is eaten by its
/// corners' bends, or a piece is shorter than the resolution.
pub(crate) fn bent(pts: &[Point2], t: f64, r: f64, on_left: bool) -> Option<Vec<Segment>> {
    let n = pts.len().checked_sub(1)?;
    if n == 0 || !(t >= SHORTEST && r >= SHORTEST) {
        return None;
    }
    let s = if on_left { 1.0 } else { -1.0 };
    let dir = |k: usize| unit(pts[k + 1] - pts[k]);
    // Each corner: its turn, drawn and offset radii, and the trim.
    let mut corners: Vec<(f64, f64, f64, f64)> = Vec::new();
    for k in 0..n - 1 {
        let (a, b) = (dir(k), dir(k + 1));
        let phi = math::atan2(a.x * b.y - a.y * b.x, a.x * b.x + a.y * b.y);
        if phi.abs() >= PI - 1e-9 || phi.abs() <= 1e-12 {
            return None;
        }
        let towards = (phi > 0.0) == (s > 0.0);
        let (drawn, other) = if towards { (r + t, r) } else { (r, r + t) };
        corners.push((phi, drawn, other, drawn * math::tan(0.5 * phi.abs())));
    }
    let mut drawn = Vec::with_capacity(n);
    let mut moved = Vec::with_capacity(n);
    for k in 0..n {
        let before = if k == 0 { 0.0 } else { corners[k - 1].3 };
        let after = if k + 1 == n { 0.0 } else { corners[k].3 };
        let h = dir(k);
        if pts[k].distance(pts[k + 1]) - before - after < SHORTEST {
            return None;
        }
        let (a, b) = (pts[k] + h * before, pts[k + 1] - h * after);
        let m = left(h) * (s * t);
        drawn.push((a, b));
        moved.push((a + m, b + m));
    }
    let mut out = Vec::new();
    let mut back = Vec::new();
    for k in 0..n {
        out.push(line(100 + k as u128, drawn[k].0, drawn[k].1)?);
        if k + 1 < n {
            let (phi, d, o, _) = corners[k];
            let h = dir(k);
            let turn = if phi > 0.0 { left(h) } else { left(h) * -1.0 };
            let centre = drawn[k].1 + turn * d;
            let ccw = phi > 0.0;
            out.push(arc(
                300 + k as u128,
                centre,
                d,
                drawn[k].1,
                drawn[k + 1].0,
                ccw,
            )?);
            back.push((
                k,
                arc(400 + k as u128, centre, o, moved[k + 1].0, moved[k].1, !ccw)?,
            ));
        }
    }
    out.push(line(1, drawn[n - 1].1, moved[n - 1].1)?);
    for k in (0..n).rev() {
        if let Some((_, a)) = back.iter().find(|(j, _)| *j == k) {
            out.push(a.clone());
        }
        out.push(line(200 + k as u128, moved[k].1, moved[k].0)?);
    }
    out.push(line(2, moved[0].0, drawn[0].0)?);
    Some(out)
}

/// A cheek's loop (ryucad 42.C): the region between `sec`'s far side
/// (its drawn side for a form standing `up`, its offset side otherwise)
/// and the sheet's near plane (`-t` up, `0` down), out along the walk to
/// `end` (at or past the far side's end, where its wall stands). Each
/// piece shorter than the resolution is left out; `None` where `sec`
/// has no far side.
pub(crate) fn cheek(sec: &[Segment], up: bool, t: f64, end: f64) -> Option<Vec<Segment>> {
    let far = |k: u128| {
        if up {
            (100..200).contains(&k) || (300..400).contains(&k)
        } else {
            (200..300).contains(&k) || (400..500).contains(&k)
        }
    };
    let mut out: Vec<Segment> = sec.iter().filter(|s| far(s.key.0)).cloned().collect();
    let a = {
        let f = out.first()?;
        f.curve.point(f.t0)
    };
    let b = {
        let l = out.last()?;
        l.curve.point(l.t1)
    };
    if up {
        // The drawn side runs from the start to the tip: out, down to
        // the sheet's back, home.
        let near = -t;
        out.extend(line(501, b, Point2::new(end, b.y)));
        out.extend(line(502, Point2::new(end, b.y), Point2::new(end, near)));
        out.extend(line(503, Point2::new(end, near), Point2::new(a.x, near)));
        out.extend(line(504, Point2::new(a.x, near), a));
    } else {
        // The offset side runs from the tip back to the start: up to the
        // sheet's face, out, down to the tip.
        let near = 0.0;
        out.extend(line(504, b, Point2::new(b.x, near)));
        out.extend(line(503, Point2::new(b.x, near), Point2::new(end, near)));
        out.extend(line(502, Point2::new(end, near), Point2::new(end, a.y)));
        out.extend(line(501, Point2::new(end, a.y), a));
    }
    Some(out)
}

/// `pts` offset `t` to its left (`on_left`) or right, each corner
/// mitred: where the neighbouring offset lines meet (ryucad 45.B).
/// `None` where a corner folds back.
pub(crate) fn mitred(pts: &[Point2], t: f64, on_left: bool) -> Option<Vec<Point2>> {
    let n = pts.len().checked_sub(1)?;
    let s = if on_left { t } else { -t };
    let normal = |k: usize| left(unit(pts[k + 1] - pts[k]));
    let mut out = Vec::with_capacity(n + 1);
    out.push(pts[0] + normal(0) * s);
    for j in 1..n {
        let (a, b) = (normal(j - 1), normal(j));
        let c = 1.0 + a.x * b.x + a.y * b.y;
        if c <= 1e-9 {
            return None;
        }
        out.push(pts[j] + (a + b) * (s / c));
    }
    out.push(pts[n] + normal(n - 1) * s);
    Some(out)
}

/// The closed section along `pts` with sharp corners (ryucad 45.B): the
/// drawn polyline and its mitred offset `t` to the left (`on_left`) or
/// right, keyed as [`bent`] keys them (no arcs).
pub(crate) fn sharp(pts: &[Point2], t: f64, on_left: bool) -> Option<Vec<Segment>> {
    let n = pts.len().checked_sub(1)?;
    let moved = mitred(pts, t, on_left)?;
    let mut out = Vec::new();
    for k in 0..n {
        out.push(line(100 + k as u128, pts[k], pts[k + 1])?);
    }
    out.push(line(1, pts[n], moved[n])?);
    for k in (0..n).rev() {
        out.push(line(200 + k as u128, moved[k + 1], moved[k])?);
    }
    out.push(line(2, moved[0], pts[0])?);
    Some(out)
}
