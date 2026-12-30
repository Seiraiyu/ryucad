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

/// How near one circle a free-form wall must keep for more than half a
/// turn to be a hole's with something else on the same face (a keyway),
/// over its radius. Half a turn of a letter's side isn't within ten times
/// a font's own error of a circle, unless its bowls are drawn as circles.
const ROUND: f64 = 2e-3;

/// The furthest apart two sampled normals of one piece of a wall are,
/// radians: three of the mesh's steps.
const CLOSE: f64 = 0.3;

/// The same as [`SAME`] for a wall that isn't a plain cylinder, whose axis may be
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
    /// Places on it, for a fitted one.
    pub seen: Vec<Seen>,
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

    /// Whether two that touch are one wall: free-form ones are each fitted
    /// apart, so the halves of a dot that isn't quite round differ more.
    pub fn joins(&self, o: &Wall) -> bool {
        match (self.plain, o.plain) {
            (true, true) => self.coaxial(o),
            (false, false) => self.lines_up(o, LOOSE, 0.1 * self.radius.max(o.radius)),
            _ => false,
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

/// A place on a wall, seen from its axis: which way, how far off, and its
/// outward normal.
#[derive(Clone, Copy)]
pub struct Seen {
    pub way: Vector3,
    pub off: f64,
    pub normal: Vector3,
}

/// A round wall's axis, a point of it and the radius there.
pub struct Round {
    pub origin: Point3,
    pub axis: UnitVector3,
    pub radius: f64,
    pub plain: bool,
    pub seen: Vec<Seen>,
}

/// What a face is to the hole rules.
pub enum Kind {
    /// Flat, or a stud's side.
    Outward,
    Passed(Passed),
    Wall(Round),
    /// Its shape has to be sampled: [`fitted`].
    Free,
}

/// `span` is no more than how far across the face is.
pub fn kind(surface: &Surface, sense: Sense, span: impl Fn() -> f64) -> Kind {
    let inward = sense != Sense::Forward;
    match surface {
        Surface::Plane(_) => Kind::Outward,
        // Their own normals point away from the axis or the centre.
        Surface::Cylinder(_) | Surface::Cone(_) | Surface::Sphere(_) if !inward => Kind::Outward,
        Surface::Cylinder(k) => axis_of(surface, k.radius(), true),
        // As wide as the narrowest centre drill's point (60 degrees).
        Surface::Cone(k) if k.half_angle() >= FRAC_PI_6 - 1e-9 => Kind::Passed(Passed::Point),
        Surface::Cone(k) => axis_of(surface, k.radius(), false),
        Surface::Sphere(_) => Kind::Passed(Passed::NotStraight),
        // One so far across, over what it bends by, either bends a fifth of
        // a radian along itself or is an opening wider than it is deep. The
        // rest are held to their shape like any other.
        Surface::Torus(k) if span() >= 0.3 * k.major().max(k.minor()) => {
            Kind::Passed(Passed::NotStraight)
        }
        Surface::Pipe(k) if !inward && span() >= 0.3 * k.radius() => {
            Kind::Passed(Passed::NotStraight)
        }
        _ => Kind::Free,
    }
}

fn axis_of(surface: &Surface, radius: f64, plain: bool) -> Kind {
    let f = surface.frame().expect("a cylinder or a cone has one");
    Kind::Wall(Round {
        origin: f.origin(),
        axis: f.z(),
        radius,
        plain,
        seen: Vec::new(),
    })
}

/// A free-form face from points on it and its outward normals there.
pub enum Fitted {
    Is(Kind),
    /// Straight, and more than half a turn of it lies on this circle, but
    /// not all of it.
    Partly(Round),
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
        return passed(Passed::Bent);
    }
    let [x, y] = across(axis);
    let flat = down(&s, axis);
    let at = centre(&flat);
    // How far each point is from it, and by how much its normal misses it.
    let seen: Vec<(f64, f64)> = flat
        .iter()
        .map(|[px, py, mx, my]| {
            let (dx, dy) = (at[0] - px, at[1] - py);
            (dx * mx + dy * my, (dx * my - dy * mx).abs())
        })
        .collect();
    let radius = seen.iter().map(|(t, _)| t).sum::<f64>() / seen.len() as f64;
    let up = s
        .iter()
        .map(|(p, _)| (*p - Point3::ORIGIN).dot(axis))
        .sum::<f64>()
        * k;
    let round = |at: [f64; 2], radius: f64, points: &[&[f64; 4]]| {
        let seen = points.iter().filter_map(|[px, py, mx, my]| {
            let d = x * (px - at[0]) + y * (py - at[1]);
            Some(Seen {
                way: d.normalize()?.get(),
                off: d.length(),
                normal: x * *mx + y * *my,
            })
        });
        Round {
            origin: Point3::ORIGIN + x * at[0] + y * at[1] + axis * up,
            axis: axis.normalize().expect("a unit vector"),
            radius,
            plain: false,
            seen: seen.collect(),
        }
    };
    let level = lean.abs() > 1e-3
        || seen
            .iter()
            .all(|(t, _)| (t - radius).abs() <= 0.02 * radius.abs());
    if at.iter().all(|v| v.is_finite())
        && level
        && seen.iter().all(|(t, off)| *off <= 0.05 * t.abs())
    {
        if seen.iter().all(|(t, _)| *t < 0.0) {
            return Fitted::Is(Kind::Outward);
        }
        if seen.iter().all(|(t, _)| *t > 0.0) {
            let all: Vec<&[f64; 4]> = flat.iter().collect();
            return Fitted::Is(Kind::Wall(round(at, radius, &all)));
        }
    }
    if let Some((at, radius, on)) = circle(&flat) {
        return Fitted::Partly(round(at, radius, &on));
    }
    passed(match past_half(&turns(&flat), 0.1) {
        true => Passed::NotRound,
        false => Passed::HalfTurn,
    })
}

/// `s` seen along `axis`: each point, and its normal.
fn down(s: &[(Point3, Vector3)], axis: Vector3) -> Vec<[f64; 4]> {
    let [x, y] = across(axis);
    s.iter()
        .filter_map(|(p, n)| {
            let (d, m) = (*p - Point3::ORIGIN, (*n - axis * n.dot(axis)).normalize()?);
            Some([d.dot(x), d.dot(y), m.get().dot(x), m.get().dot(y)])
        })
        .collect()
}

/// The point nearest every normal's line.
fn centre(flat: &[[f64; 4]]) -> [f64; 2] {
    let (mut a, mut b, mut c, mut e, mut f) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for [px, py, mx, my] in flat {
        let (xx, xy, yy) = (1.0 - mx * mx, -mx * my, 1.0 - my * my);
        a += xx;
        b += xy;
        c += yy;
        e += xx * px + xy * py;
        f += xy * px + yy * py;
    }
    let det = a * c - b * b;
    [(c * e - b * f) / det, (a * f - b * e) / det]
}

/// Which way each normal points.
fn turns(flat: &[[f64; 4]]) -> Vec<[f64; 2]> {
    flat.iter()
        .map(|[_, _, mx, my]| {
            let t = ryukei::math::atan2(*my, *mx);
            [t, t]
        })
        .collect()
}

/// The furthest from round an opening may be and still be taken for a hole
/// that isn't: its widest radius over its narrowest. A tenth off round
/// each way, two lobes or three, is 1.22.
const NEARLY: f64 = 1.35;

/// What walls that touch, none of them round alone, make together.
#[derive(Debug, PartialEq)]
pub enum Ring {
    /// They curve outwards only: a stud's side.
    Outward,
    /// They go no more than half a turn round.
    Part,
    /// They go further, but are shallower than they are wide, or far from
    /// round.
    Open,
    /// As deep as it is wide, and nearly round: maybe a hole.
    Deep(UnitVector3),
}

/// What the walls that `s` are points and outward normals of make;
/// `outline` are more of their points.
pub fn ring(s: &[(Point3, Vector3)], outline: &[Point3]) -> Ring {
    let few: Vec<&(Point3, Vector3)> = s.iter().step_by(s.len().div_ceil(200).max(1)).collect();
    let behind = |(p, n): &(Point3, Vector3)| {
        few.iter()
            .all(|(q, _)| (*q - *p).dot(*n) <= 0.01 * (*q - *p).length())
    };
    if few.iter().all(|x| behind(x)) {
        return Ring::Outward;
    }
    let axis = axis(s);
    let flat = down(s, axis);
    if !past_half(&turns(&flat), 0.1) {
        return Ring::Part;
    }
    let extent = |all: &mut dyn Iterator<Item = f64>| {
        let (lo, hi) = all.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| {
            (a.min(v), b.max(v))
        });
        hi - lo
    };
    let points = s.iter().map(|(p, _)| p).chain(outline);
    let deep = extent(&mut points.map(|p| (*p - Point3::ORIGIN).dot(axis)));
    let narrow = (0..18)
        .map(|i| {
            let (sin, cos) = ryukei::math::sin_cos(PI * f64::from(i) / 18.0);
            extent(&mut flat.iter().map(|[x, y, ..]| x * cos + y * sin))
        })
        .fold(f64::INFINITY, f64::min);
    let at = centre(&flat);
    let off = |[x, y, ..]: &[f64; 4]| {
        let (dx, dy) = (x - at[0], y - at[1]);
        (dx * dx + dy * dy).sqrt()
    };
    let least = flat.iter().map(off).fold(f64::INFINITY, f64::min);
    let most = flat.iter().map(off).fold(0.0, f64::max);
    // They look at each other, not away.
    let facing: f64 = flat
        .iter()
        .map(|[x, y, mx, my]| (at[0] - x) * mx + (at[1] - y) * my)
        .sum();
    match axis.normalize() {
        Some(u) if deep >= narrow && facing > 0.0 && most <= NEARLY * least => Ring::Deep(u),
        _ => Ring::Open,
    }
}

/// A circle's centre and radius, and the points on it with their normals.
type Circle<'a> = ([f64; 2], f64, Vec<&'a [f64; 4]>);

/// The circle more than half a turn of `flat` (points and their normals)
/// lies on from inside, within [`ROUND`], with the points that do. Each
/// pair of normals that cross gives one to try.
fn circle(flat: &[[f64; 4]]) -> Option<Circle<'_>> {
    // In the order they come round it.
    let mut sorted: Vec<(f64, &[f64; 4])> = flat
        .iter()
        .map(|p| (ryukei::math::atan2(p[3], p[2]), p))
        .collect();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
    let few: Vec<&[f64; 4]> = flat
        .iter()
        .step_by(flat.len().div_ceil(60).max(1))
        .collect();
    let mut best = (0.0, [0.0; 2], 0.0);
    let on = |[px, py, mx, my]: &[f64; 4], at: [f64; 2], r: f64| {
        let (dx, dy) = (at[0] - px, at[1] - py);
        let d = (dx * dx + dy * dy).sqrt();
        (d - r).abs() <= ROUND * r && dx * mx + dy * my >= 0.995 * d
    };
    for (i, [ax, ay, mx, my]) in few.iter().enumerate() {
        for [bx, by, nx, ny] in &few[..i] {
            let det = mx * ny - my * nx;
            if det.abs() < 0.3 {
                continue;
            }
            let (dx, dy) = (bx - ax, by - ay);
            let (t, u) = ((dx * ny - dy * nx) / det, (dx * my - dy * mx) / det);
            if t <= 0.0 || (t - u).abs() > 2.0 * ROUND * t {
                continue;
            }
            let at = [ax + mx * t, ay + my * t];
            // How much of it the wall covers, from each point to the next
            // where they are close enough to be on one piece.
            let (mut first, mut last, mut arc) = (None, 0.0, 0.0);
            for (a, _) in sorted.iter().filter(|(_, p)| on(p, at, t)) {
                match first {
                    None => first = Some(*a),
                    Some(_) if a - last <= CLOSE => arc += a - last,
                    Some(_) => {}
                }
                last = *a;
            }
            if let Some(round) = first.map(|f| f + TAU - last).filter(|g| *g <= CLOSE) {
                arc += round;
            }
            if arc > best.0 {
                best = (arc, at, t);
            }
        }
    }
    // Points on half a turn are never further apart than half a turn, but
    // for their normals' rounding.
    let (arc, at, r) = best;
    (arc > PI + 0.02).then(|| (at, r, flat.iter().filter(|p| on(p, at, r)).collect()))
}

/// The direction walls run along, from points on them and their normals.
pub fn axis(s: &[(Point3, Vector3)]) -> Vector3 {
    let k = 1.0 / s.len().max(1) as f64;
    let mean = s.iter().fold(Vector3::ZERO, |m, (_, n)| m + *n) * k;
    least_axis(s, mean)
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
                let Fitted::Is(Kind::Wall(w)) = fitted(&wall(turn, taper, 1.0, -1.0)) else {
                    panic!("{turn} {taper} isn't a wall")
                };
                let (at, axis, r) = (w.origin, w.axis, w.radius);
                let u = Vector3::new(1.0, 2.0, 3.0).normalize().unwrap().get();
                assert!(axis.get().cross(u).length() < 1e-6, "{turn} {taper}");
                let d = at - Point3::new(0.1, 0.0, 0.2);
                assert!((d - u * d.dot(u)).length() < 1e-8);
                assert!((r - 0.003 - taper * 0.02).abs() < 1e-5, "{r}");
                let stud = fitted(&wall(turn, taper, 1.0, 1.0));
                assert!(matches!(stud, Fitted::Is(Kind::Outward)));
            }
        }
        // An oval opening.
        assert!(matches!(
            fitted(&wall(TAU, 0.0, 2.0, -1.0)),
            Fitted::Is(Kind::Passed(Passed::NotRound))
        ));
        // A round one with a keyway's far side on the same face.
        let mut keyed = wall(5.5, 0.0, 1.0, -1.0);
        let [x, y] = across(Vector3::new(1.0, 2.0, 3.0).normalize().unwrap().get());
        let (sin, cos) = ryukei::math::sin_cos((5.5 + TAU) / 2.0);
        let out = x * cos + y * sin;
        for i in -5..=5 {
            let across = (x * -sin + y * cos) * (f64::from(i) * 1e-4);
            keyed.push((
                Point3::new(0.1, 0.0, 0.2) + out * 0.004 + across,
                out * -1.0,
            ));
        }
        let Fitted::Partly(w) = fitted(&keyed) else {
            panic!("a keyed bore isn't partly round")
        };
        assert!((w.radius - 0.003).abs() < 1e-5, "{}", w.radius);
        // A wide taper is a point's.
        assert!(matches!(
            fitted(&wall(TAU, 1.0, 1.0, -1.0)),
            Fitted::Is(Kind::Passed(Passed::Bent))
        ));
    }
}
