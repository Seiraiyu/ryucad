//! Which of a body's faces may be a round hole's wall. Each face that
//! curves is a candidate, something that can't be told, or passed over by
//! one of the rules [`Passed`] names. A kind of surface not named here is
//! sampled like any free-form one.

use ryukei::geom::{Point3, Surface, UnitVector3, Vector3};
use ryukei::topo::{FaceId, Sense};
use ryumfg::Passed;
use std::f64::consts::{FRAC_PI_6, PI, TAU};

/// How far apart two walls of one hole may lie, in place and in radius,
/// metres: a file's rounding, far below any drill's.
pub const SAME: f64 = 1e-7;

/// The most two such walls' unit axes may differ.
const ALONG: f64 = 1e-9;

/// The same for a wall that isn't a plain cylinder, whose axis may be
/// fitted: over its radius, and between unit axes.
const LOOSE: f64 = 1e-2;

/// An inward wall, straight along an axis.
pub struct Wall {
    pub face: FaceId,
    pub name: String,
    pub origin: Point3,
    pub axis: UnitVector3,
    pub radius: f64,
    /// A cylinder's; else a taper's or a free-form surface's, which no
    /// rule measures.
    pub plain: bool,
}

impl Wall {
    /// How far along its axis `p` is.
    pub fn along(&self, p: Point3) -> f64 {
        (p - Point3::ORIGIN).dot(self.axis.get())
    }

    /// The point of its axis that `t` along it is.
    pub fn at(&self, t: f64) -> Point3 {
        self.origin + self.axis.get() * (t - self.along(self.origin))
    }

    pub fn coaxial(&self, o: &Wall) -> bool {
        (self.radius - o.radius).abs() <= SAME && self.lines_up(o, ALONG, SAME)
    }

    /// Whether they may be walls of one hole.
    pub fn aligned(&self, o: &Wall) -> bool {
        match self.plain && o.plain {
            true => self.coaxial(o),
            false => self.lines_up(o, LOOSE, LOOSE * self.radius.max(o.radius)),
        }
    }

    fn lines_up(&self, o: &Wall, along: f64, apart: f64) -> bool {
        let off = |a: &Wall, b: &Wall| {
            let (d, u) = (b.origin - a.origin, a.axis.get());
            (d - u * d.dot(u)).length()
        };
        self.axis.get().cross(o.axis.get()).length() <= along
            && off(self, o).min(off(o, self)) <= apart
    }

    /// Two directions across its axis, square to each other.
    pub fn across(&self) -> [Vector3; 2] {
        across(self.axis.get())
    }
}

fn across(u: Vector3) -> [Vector3; 2] {
    let least = match (u.x.abs(), u.y.abs(), u.z.abs()) {
        (x, y, z) if x <= y && x <= z => Vector3::new(1.0, 0.0, 0.0),
        (_, y, z) if y <= z => Vector3::new(0.0, 1.0, 0.0),
        _ => Vector3::new(0.0, 0.0, 1.0),
    };
    let x = (least - u * least.dot(u)).normalize().expect("across it");
    [x.get(), u.cross(x.get())]
}

/// What a face is to the hole rules.
pub enum Kind {
    /// Flat, or a stud's side.
    Outward,
    Passed(Passed),
    /// An axis, a point of it and the radius there, and whether it is a
    /// plain cylinder.
    Wall(Point3, UnitVector3, f64, bool),
    /// Its shape has to be sampled: [`fitted`].
    Free,
}

pub fn kind(surface: &Surface, sense: Sense) -> Kind {
    let inward = sense != Sense::Forward;
    match surface {
        Surface::Plane(_) => Kind::Outward,
        // Their own normals point away from the axis or the centre.
        Surface::Cylinder(_) | Surface::Cone(_) | Surface::Sphere(_) if !inward => Kind::Outward,
        Surface::Cylinder(k) => axis_of(surface, k.radius(), true),
        // As wide as the narrowest centre drill's point (60 degrees).
        Surface::Cone(k) if k.half_angle() >= FRAC_PI_6 - 1e-9 => Kind::Passed(Passed::Point),
        Surface::Cone(k) => axis_of(surface, k.radius(), false),
        Surface::Sphere(_) | Surface::Torus(_) | Surface::Pipe(_) => {
            Kind::Passed(Passed::NotStraight)
        }
        _ => Kind::Free,
    }
}

fn axis_of(surface: &Surface, radius: f64, plain: bool) -> Kind {
    let f = surface.frame().expect("a cylinder or a cone has one");
    Kind::Wall(f.origin(), f.z(), radius, plain)
}

/// A free-form face from points on it and its outward normals there.
pub enum Fitted {
    Is(Kind),
    /// Straight, and it goes more than half way round, but not on a circle.
    Odd,
}

/// What a free-form face is. A straight wall's normals all make one angle
/// with its axis, and a round one's all pass through it.
pub fn fitted(all: &[(Point3, Vector3)]) -> Fitted {
    let step = all.len().div_ceil(300).max(1);
    let s: Vec<(Point3, Vector3)> = all.iter().step_by(step).copied().collect();
    let passed = |w| Fitted::Is(Kind::Passed(w));
    let k = 1.0 / s.len().max(1) as f64;
    let mean = s.iter().fold(Vector3::ZERO, |m, (_, n)| m + *n) * k;
    let bent = s.iter().map(|(_, n)| (*n - mean).length());
    if bent.fold(0.0, f64::max) < 0.05 {
        return passed(Passed::Flat);
    }
    let axis = least_axis(&s, mean);
    let lean = mean.dot(axis);
    if lean.abs() >= 0.5 || s.iter().any(|(_, n)| (n.dot(axis) - lean).abs() > 0.1) {
        return passed(Passed::NotStraight);
    }
    // Seen along the axis: each point, and its normal.
    let [x, y] = across(axis);
    let flat: Vec<[f64; 4]> = s
        .iter()
        .filter_map(|(p, n)| {
            let (d, m) = (*p - Point3::ORIGIN, (*n - axis * n.dot(axis)).normalize()?);
            Some([d.dot(x), d.dot(y), m.get().dot(x), m.get().dot(y)])
        })
        .collect();
    // The point nearest every normal's line.
    let (mut a, mut b, mut c, mut e, mut f) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for [px, py, mx, my] in &flat {
        let (xx, xy, yy) = (1.0 - mx * mx, -mx * my, 1.0 - my * my);
        a += xx;
        b += xy;
        c += yy;
        e += xx * px + xy * py;
        f += xy * px + yy * py;
    }
    let det = a * c - b * b;
    let at = [(c * e - b * f) / det, (a * f - b * e) / det];
    let seen: Vec<(f64, f64)> = flat
        .iter()
        .map(|[px, py, mx, my]| {
            let (dx, dy) = (at[0] - px, at[1] - py);
            (dx * mx + dy * my, (dx * my - dy * mx).abs())
        })
        .collect();
    if at.iter().all(|v| v.is_finite()) && seen.iter().all(|(t, off)| *off <= 0.05 * t.abs()) {
        if seen.iter().all(|(t, _)| *t < 0.0) {
            return Fitted::Is(Kind::Outward);
        }
        if seen.iter().all(|(t, _)| *t > 0.0) {
            let up = s
                .iter()
                .map(|(p, _)| (*p - Point3::ORIGIN).dot(axis))
                .sum::<f64>()
                * k;
            let radius = seen.iter().map(|(t, _)| t).sum::<f64>() / seen.len() as f64;
            let origin = Point3::ORIGIN + x * at[0] + y * at[1] + axis * up;
            let axis = axis.normalize().expect("a unit vector");
            return Fitted::Is(Kind::Wall(origin, axis, radius, false));
        }
    }
    let turns: Vec<[f64; 2]> = flat
        .iter()
        .map(|[_, _, mx, my]| {
            let t = ryukei::math::atan2(*my, *mx);
            [t, t]
        })
        .collect();
    // Two places that look at each other across the air between them.
    let facing = flat.iter().enumerate().any(|(i, [px, py, mx, my])| {
        flat[..i].iter().any(|[qx, qy, nx, ny]| {
            let (dx, dy) = (qx - px, qy - py);
            mx * nx + my * ny < -0.5 && dx * mx + dy * my > 0.0 && dx * nx + dy * ny < 0.0
        })
    });
    match (past_half(&turns, 0.1), facing) {
        (true, true) => Fitted::Odd,
        // A boss that isn't round.
        (true, false) => Fitted::Is(Kind::Outward),
        (false, _) => passed(Passed::HalfTurn),
    }
}

/// The direction `s`'s normals vary least along: their covariance's
/// least axis, by Jacobi's rotations.
fn least_axis(s: &[(Point3, Vector3)], mean: Vector3) -> Vector3 {
    let mut m = [[0.0f64; 3]; 3];
    for (_, n) in s {
        let d = *n - mean;
        let d = [d.x, d.y, d.z];
        for (i, row) in m.iter_mut().enumerate() {
            for (j, v) in row.iter_mut().enumerate() {
                *v += d[i] * d[j];
            }
        }
    }
    let mut v = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for _ in 0..30 {
        for (p, q) in [(0, 1), (0, 2), (1, 2)] {
            if m[p][q] == 0.0 {
                continue;
            }
            let t = 0.5 * ryukei::math::atan2(2.0 * m[p][q], m[q][q] - m[p][p]);
            let (sin, cos) = ryukei::math::sin_cos(t);
            for row in m.iter_mut().chain(v.iter_mut()) {
                (row[p], row[q]) = (cos * row[p] - sin * row[q], sin * row[p] + cos * row[q]);
            }
            let (a, b) = (m[p], m[q]);
            m[p] = std::array::from_fn(|j| cos * a[j] - sin * b[j]);
            m[q] = std::array::from_fn(|j| sin * a[j] + cos * b[j]);
        }
    }
    let i = (0..3).fold(0, |a, b| if m[b][b] < m[a][a] { b } else { a });
    let u = Vector3::new(v[0][i], v[1][i], v[2][i]);
    u.normalize().map_or(u, |u| u.get())
}

/// Whether `arcs`, ranges of angle about one axis, don't fit together in
/// half a turn, by more than `slack` radians.
pub fn past_half(arcs: &[[f64; 2]], slack: f64) -> bool {
    let mut arcs: Vec<[f64; 2]> = arcs
        .iter()
        .map(|[a, b]| {
            let from = a.rem_euclid(TAU);
            [from, from + (b - a)]
        })
        .collect();
    arcs.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let Some(first) = arcs.first().copied() else {
        return false;
    };
    // The widest gap, the one round to the first arc again included.
    let (mut end, mut gap) = (first[1], 0.0f64);
    for a in &arcs[1..] {
        gap = gap.max(a[0] - end);
        end = end.max(a[1]);
    }
    gap.max(first[0] + TAU - end) < PI - slack
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arcs_that_fit_in_half_a_turn_and_arcs_that_dont() {
        let deg = |a: f64, b: f64| [a.to_radians(), b.to_radians()];
        for (arcs, past) in [
            (vec![], false),
            (vec![deg(10.0, 100.0)], false),
            (vec![deg(0.0, 180.0)], false),
            (vec![deg(0.0, 181.0)], true),
            (vec![deg(-5.0, 165.0), deg(175.0, 345.0)], true),
            // Two short arcs across from each other; two stacked corners.
            (vec![deg(0.0, 60.0), deg(180.0, 240.0)], true),
            (vec![deg(0.0, 90.0), deg(0.0, 90.0)], false),
            (vec![deg(0.0, 90.0), deg(90.0, 180.0)], false),
            // Across the start of the circle.
            (vec![deg(350.0, 380.0), deg(-40.0, 0.0)], false),
            (vec![deg(0.0, 400.0)], true),
        ] {
            assert_eq!(past_half(&arcs, 1e-6), past, "{arcs:?}");
        }
    }

    /// Points on a wall round an axis that leans, `turn` of it, whose
    /// radius grows by `taper` along it.
    fn wall(turn: f64, taper: f64, squash: f64, inward: f64) -> Vec<(Point3, Vector3)> {
        let axis = Vector3::new(1.0, 2.0, 3.0).normalize().unwrap().get();
        let [x, y] = across(axis);
        let mut out = Vec::new();
        for i in 0..=40 {
            for j in 0..=4 {
                let (sin, cos) = ryukei::math::sin_cos(turn * f64::from(i) / 40.0);
                let h = 0.01 * f64::from(j);
                let r = 0.003 + taper * h;
                let p =
                    Point3::new(0.1, 0.0, 0.2) + x * (r * cos) + y * (r * squash * sin) + axis * h;
                let n = (x * cos + y * (sin / squash) - axis * taper) * inward;
                out.push((p, n.normalize().unwrap().get()));
            }
        }
        out
    }

    #[test]
    fn free_form_walls_are_known_by_their_normals() {
        for turn in [0.4, 2.0, TAU] {
            for taper in [0.0, 0.05] {
                let Fitted::Is(Kind::Wall(at, axis, r, false)) =
                    fitted(&wall(turn, taper, 1.0, -1.0))
                else {
                    panic!("{turn} {taper} isn't a wall")
                };
                let u = Vector3::new(1.0, 2.0, 3.0).normalize().unwrap().get();
                assert!(axis.get().cross(u).length() < 1e-6, "{turn} {taper}");
                let d = at - Point3::new(0.1, 0.0, 0.2);
                assert!((d - u * d.dot(u)).length() < 1e-8);
                assert!((r - 0.003 - taper * 0.02).abs() < 1e-5, "{r}");
                let stud = fitted(&wall(turn, taper, 1.0, 1.0));
                assert!(matches!(stud, Fitted::Is(Kind::Outward)));
            }
        }
        // An oval opening, and an oval boss.
        assert!(matches!(fitted(&wall(TAU, 0.0, 2.0, -1.0)), Fitted::Odd));
        assert!(matches!(
            fitted(&wall(TAU, 0.0, 2.0, 1.0)),
            Fitted::Is(Kind::Outward)
        ));
        // A wide taper is a point's.
        assert!(matches!(
            fitted(&wall(TAU, 1.0, 1.0, -1.0)),
            Fitted::Is(Kind::Passed(Passed::NotStraight))
        ));
    }
}
