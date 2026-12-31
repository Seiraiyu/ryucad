//! Whether two pieces of an Altium board's copper keep a clearance in the
//! file itself, before any rounding (#2501): judged exactly, on Altium's
//! own integers (1/10,000 mil), so a gap that only the import's rounding
//! put under its rule can be told from one that is short in the file.
//!
//! Handled: straight tracks, vias, and pads turned a multiple of 90
//! degrees that are round, oval, rectangular or rounded. Each is a convex
//! core (a point, a segment or a box) grown by a radius. Anything else
//! isn't judged, and what isn't judged is never said to keep its rule.

/// Units a file's unit is cut into, so that half a width and a rounded
/// corner of a whole percent of a side are whole numbers.
const SCALE: i128 = 200;

type Pt = [i128; 2];

/// A piece of copper: a convex core grown by a radius, in 1/200 of a
/// file's unit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    /// Its corners in order: one (a point), two (a segment) or four.
    core: Vec<Pt>,
    radius: i128,
}

fn scaled(p: [i32; 2]) -> Pt {
    p.map(|v| i128::from(v) * SCALE)
}

impl Piece {
    pub fn track(a: [i32; 2], b: [i32; 2], width: i32) -> Option<Piece> {
        (width > 0).then(|| Piece {
            core: if a == b {
                vec![scaled(a)]
            } else {
                vec![scaled(a), scaled(b)]
            },
            radius: i128::from(width) * (SCALE / 2),
        })
    }

    /// A round piece: a via, a round pad, a drill.
    pub fn disc(at: [i32; 2], diameter: i32) -> Option<Piece> {
        Piece::track(at, at, diameter)
    }

    /// A box centred at `at`, `size` before its turn, its corners' radius
    /// `percent` of its smaller side (50 a full round); `None` unless the
    /// turn is a multiple of 90 degrees.
    pub fn pad(at: [i32; 2], size: [i32; 2], rotation: f64, percent: u8) -> Option<Piece> {
        if size[0] <= 0 || size[1] <= 0 || percent > 50 {
            return None;
        }
        let quarter = rotation / 90.0;
        if !quarter.is_finite() || quarter != quarter.trunc() {
            return None;
        }
        let [w, h] = if quarter % 2.0 == 0.0 {
            size
        } else {
            [size[1], size[0]]
        };
        // `percent / 100` of a side, in 1/200 of a unit.
        let radius = i128::from(w.min(h)) * i128::from(percent) * (SCALE / 100);
        let half = |v: i32| i128::from(v) * (SCALE / 2) - radius;
        let ([x, y], [dx, dy]) = (scaled(at), [half(w), half(h)]);
        let core = match (dx, dy) {
            (0, 0) => vec![[x, y]],
            (0, _) => vec![[x, y - dy], [x, y + dy]],
            (_, 0) => vec![[x - dx, y], [x + dx, y]],
            _ => vec![
                [x - dx, y - dy],
                [x + dx, y - dy],
                [x + dx, y + dy],
                [x - dx, y + dy],
            ],
        };
        Some(Piece { core, radius })
    }

    /// Its sides, a point's being the point twice.
    fn sides(&self) -> impl Iterator<Item = (Pt, Pt)> + '_ {
        let n = self.core.len();
        let sides = if n == 4 { 4 } else { 1 };
        (0..sides).map(move |i| (self.core[i], self.core[(i + 1) % n]))
    }

    /// Whether `p` is in its core, for a core with an inside.
    fn holds(&self, p: Pt) -> bool {
        self.core.len() == 4 && (0..2).all(|i| self.core[0][i] <= p[i] && p[i] <= self.core[2][i])
    }
}

/// Whether `a` and `b` are at least `need` (a file's units) apart, a gap of
/// exactly `need` keeping it. `None` where the numbers are too large to
/// say.
pub fn keeps(a: &Piece, b: &Piece, need: i64) -> Option<bool> {
    let reach = i128::from(need)
        .checked_mul(SCALE)?
        .checked_add(a.radius)?
        .checked_add(b.radius)?;
    if need <= 0 {
        return None;
    }
    if a.holds(b.core[0]) || b.holds(a.core[0]) {
        return Some(false);
    }
    for s in a.sides() {
        for t in b.sides() {
            if cross_over(s, t)?
                || !clear_of(s.0, t, reach)?
                || !clear_of(s.1, t, reach)?
                || !clear_of(t.0, s, reach)?
                || !clear_of(t.1, s, reach)?
            {
                return Some(false);
            }
        }
    }
    Some(true)
}

fn minus(a: Pt, b: Pt) -> Pt {
    [a[0] - b[0], a[1] - b[1]]
}

fn dot(a: Pt, b: Pt) -> Option<i128> {
    a[0].checked_mul(b[0])?.checked_add(a[1].checked_mul(b[1])?)
}

fn cross(a: Pt, b: Pt) -> Option<i128> {
    a[0].checked_mul(b[1])?.checked_sub(a[1].checked_mul(b[0])?)
}

/// Whether `p` is at least `reach` from the segment `s`.
fn clear_of(p: Pt, s: (Pt, Pt), reach: i128) -> Option<bool> {
    let far = |v: Pt| Some(dot(v, v)? >= reach.checked_mul(reach)?);
    let (d, w) = (minus(s.1, s.0), minus(p, s.0));
    let (along, len2) = (dot(w, d)?, dot(d, d)?);
    if along <= 0 {
        return far(w);
    }
    if along >= len2 {
        return far(minus(p, s.1));
    }
    let off = cross(d, w)?;
    Some(off.checked_mul(off)? >= reach.checked_mul(reach)?.checked_mul(len2)?)
}

/// Whether two segments cross at a point inside both; a touch at an end
/// is [`clear_of`]'s.
fn cross_over(s: (Pt, Pt), t: (Pt, Pt)) -> Option<bool> {
    let side = |a: Pt, b: Pt, p: Pt| Some(cross(minus(b, a), minus(p, a))?.signum());
    Some(
        side(s.0, s.1, t.0)? * side(s.0, s.1, t.1)? < 0
            && side(t.0, t.1, s.0)? * side(t.0, t.1, s.1)? < 0,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 6 mil, a step under it, a step over it.
    fn at_the_rule(gap: impl Fn(i32) -> (Piece, Piece)) {
        for (d, want) in [(0, true), (-1, false), (1, true)] {
            let (a, b) = gap(60_000 + d);
            assert_eq!(keeps(&a, &b, 60_000), Some(want), "{d} from the rule");
            assert_eq!(keeps(&b, &a, 60_000), Some(want), "{d}, turned about");
        }
    }

    #[test]
    fn a_gap_of_exactly_the_rule_keeps_it_and_a_step_less_does_not() {
        // Two parallel tracks, 10 mil and an odd width.
        at_the_rule(|g| {
            let y = 50_000 + 30_001 + g;
            (
                Piece::track([0, 0], [1_000_000, 0], 100_000).unwrap(),
                Piece::track([-7, y], [900_000, y], 60_002).unwrap(),
            )
        });
        // A via and a track's end, on a 3-4-5 slant: only steps of 5 are
        // whole there, so the rule is moved instead.
        let via = Piece::disc([0, 0], 200_000).unwrap();
        let end = Piece::track([180_000, 240_000], [500_000, 900_000], 80_000).unwrap();
        for (need, want) in [(160_000, true), (160_001, false), (159_999, true)] {
            assert_eq!(keeps(&via, &end, need), Some(want), "{need}");
        }
        // A pad's side and a via; a pad turned a quarter.
        at_the_rule(|g| {
            (
                Piece::pad([0, 0], [300_000, 100_000], 90.0, 0).unwrap(),
                Piece::disc([50_000 + 125_000 + g, 10_000], 250_000).unwrap(),
            )
        });
        // An oval pad's round end.
        at_the_rule(|g| {
            (
                Piece::pad([0, 0], [300_000, 100_000], 0.0, 50).unwrap(),
                Piece::disc([150_000 + 50_000 + g, 0], 100_000).unwrap(),
            )
        });
    }

    #[test]
    fn a_rounded_corner_is_further_than_a_square_one() {
        // On the diagonal, 100,000 past the corner each way: 141,421 from
        // a square corner; a quarter round of 20,000 gives 8,284 more.
        let via = Piece::disc([300_000, 250_000], 2).unwrap();
        let pad = |pct| Piece::pad([0, 0], [400_000, 300_000], 0.0, pct).unwrap();
        assert_eq!(keeps(&pad(0), &via, 141_420), Some(true));
        assert_eq!(keeps(&pad(0), &via, 141_421), Some(false));
        assert_eq!(keeps(&pad(10), &via, 141_421), Some(true));
        assert_eq!(keeps(&pad(10), &via, 153_846), Some(true));
        assert_eq!(keeps(&pad(10), &via, 153_847), Some(false));
    }

    #[test]
    fn copper_that_meets_never_keeps_a_rule() {
        let t = |a, b| Piece::track(a, b, 10).unwrap();
        let pad = Piece::pad([0, 0], [1_000, 1_000], 180.0, 0).unwrap();
        // Crossing, one inside the other, and one through the other.
        assert_eq!(
            keeps(&t([-50, 0], [50, 0]), &t([0, -50], [0, 50]), 1),
            Some(false)
        );
        assert_eq!(keeps(&pad, &t([0, 0], [10, 10]), 1), Some(false));
        assert_eq!(keeps(&pad, &t([-9_000, 0], [9_000, 0]), 1), Some(false));
    }

    #[test]
    fn what_cannot_be_judged_is_not_said_to_keep_its_rule() {
        assert_eq!(Piece::pad([0, 0], [10, 20], 45.0, 0), None);
        assert_eq!(Piece::pad([0, 0], [10, 20], f64::NAN, 0), None);
        assert_eq!(Piece::pad([0, 0], [10, 20], 0.0, 51), None);
        assert_eq!(Piece::track([0, 0], [1, 0], 0), None);
        let a = Piece::disc([0, 0], 10).unwrap();
        assert_eq!(keeps(&a, &a, 0), None);
        let far = |x| Piece::track([x, i32::MIN], [-x, i32::MAX], 10).unwrap();
        assert_ne!(
            keeps(&far(i32::MAX), &far(i32::MIN + 1), 10_000),
            Some(true)
        );
    }
}
