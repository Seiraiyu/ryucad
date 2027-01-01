//! The distance between two bodies, rounded to the nanometre exactly:
//! the floating-point estimate says where to look, and the exact
//! comparisons either side of a half nanometre settle it.

use std::cmp::Ordering;

use ryu_board::geom::{Nm, Point};

use super::{Body, MAX_REACH, Verdict, closer, compare, estimate};

/// The distance between two bodies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Distance {
    /// The distance rounded to the nearest nanometre, ties to even.
    pub nm: Nm,
    /// The distance in picometres, for its digits below a nanometre: on
    /// the side of `nm` and within the half nanometre of it that the exact
    /// comparisons say, its own digits there from the estimate.
    pub pm: i64,
    /// Whether the distance is exactly `nm`: never when a body is bounded.
    pub exact: bool,
    /// How far the true distance may lie from the measured one: 0 unless
    /// a body is bounded.
    pub bound: Nm,
    /// A nearest point on each body, each within a nanometre of the true
    /// nearest point (from the estimate that found it, rounded).
    pub a: Point,
    pub b: Point,
    /// The solids the nearest points lie on.
    pub a_solid: usize,
    pub b_solid: usize,
}

impl Distance {
    /// The same distance measured the other way round: `b` to `a`.
    pub fn turned(self) -> Distance {
        Distance {
            a: self.b,
            b: self.a,
            a_solid: self.b_solid,
            b_solid: self.a_solid,
            ..self
        }
    }
}

/// The distance between two bodies, or `None` when either is empty. The
/// nanometres are exact: found from floating-point estimates, then
/// settled by the exact comparisons either side of them.
pub fn distance(a: &Body, b: &Body) -> Option<Distance> {
    let est = estimate::estimate(a, b)?;
    let at = |n: i128| compare(a, b, n);
    let mut n = i128::from(est.nm.max(0));
    // Settle n - 1/2 <= distance <= n + 1/2.
    let mut steps = 0;
    loop {
        if n > 0 && at(2 * n - 1) == Ordering::Less {
            n -= 1;
        } else if at(2 * n + 1) == Ordering::Greater {
            n += 1;
        } else {
            break;
        }
        steps += 1;
        if steps == 8 {
            n = bisect(a, b);
            break;
        }
    }
    // A tie at n + 1/2 or n - 1/2 goes to the even one.
    if at(2 * n + 1) == Ordering::Equal && n % 2 == 1 {
        n += 1;
    } else if n > 0 && at(2 * n - 1) == Ordering::Equal && n % 2 == 1 {
        n -= 1;
    }
    // A bounded body's own distance is only as near as its bound.
    let side = at(2 * n);
    let exact = a.bound + b.bound == 0 && side == Ordering::Equal;
    let whole = n as i64 * 1000;
    let pm = match side {
        Ordering::Less => est.pm.clamp(whole - 500, whole - 1),
        Ordering::Equal => whole,
        Ordering::Greater => est.pm.clamp(whole + 1, whole + 500),
    };
    Some(Distance {
        nm: n as Nm,
        pm,
        exact,
        bound: a.bound + b.bound,
        ..est
    })
}

/// The whole nanometres two bodies surely lie apart: a measured distance is
/// rounded to the nearest, so a gap half a nanometre short of a rule reads
/// as the rule.
pub fn floor(a: &Body, b: &Body, d: &Distance) -> Nm {
    if d.bound > 0 {
        d.nm - d.bound - 1
    } else if d.exact || closer(a, b, d.nm) == Verdict::No {
        d.nm
    } else {
        d.nm - 1
    }
}

/// The `n` with `n - 1/2 <= distance <= n + 1/2`, by bisection: for
/// estimates far off, which floating point never gives on a board.
fn bisect(a: &Body, b: &Body) -> i128 {
    let (mut lo, mut hi) = (0i128, 2 * i128::from(MAX_REACH) + 1);
    // Invariant: distance > lo / 2 unless lo == 0; distance <= hi / 2.
    while hi - lo > 1 {
        let mid = (lo + hi) / 2;
        if compare(a, b, mid) == Ordering::Greater {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    // hi is the least doubled threshold the distance is within: the
    // distance lies in ((hi - 1) / 2, hi / 2], so it rounds to hi / 2
    // (a tie at an odd hi is the caller's).
    hi / 2
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::measure::core::{self, Core};
    use crate::measure::{BodyOptions, Solid, contains, touches, within};
    use ryu_board::geom::{Arc, Dir};
    use ryu_board::model::Polarity;
    use ryu_board::shape::{Shape, circle, rect};
    use ryu_board::symbol::Corners;

    fn p(x: i64, y: i64) -> Point {
        Point::new(x, y)
    }

    fn square(x0: i64, y0: i64, x1: i64, y1: i64) -> Body {
        let r = ryu_board::geom::Region::solid(rect(x0, y0, x1, y1, &Corners::SHARP).unwrap());
        Body::of_shape(
            &Shape::regions(Polarity::Positive, [r]),
            &BodyOptions::default(),
        )
    }

    fn disc(c: Point, r: i64) -> Body {
        let r = ryu_board::geom::Region::solid(circle(c, r).unwrap());
        Body::of_shape(
            &Shape::regions(Polarity::Positive, [r]),
            &BodyOptions::default(),
        )
    }

    #[test]
    fn regions_apart_touching_and_inside() {
        let a = square(0, 0, 100, 100);
        let d = distance(&a, &square(130, 40, 200, 60)).unwrap();
        assert_eq!((d.nm, d.exact), (30, true));
        // Any point of the facing sides between y = 40 and 60 is nearest.
        assert_eq!((d.a.x, d.b.x, d.a.y), (100, 130, d.b.y));
        assert!((40..=60).contains(&d.a.y));
        assert_eq!(touches(&a, &square(100, 100, 200, 200)), Verdict::Yes);
        assert_eq!(closer(&a, &square(100, 100, 200, 200), 1), Verdict::Yes);
        // One inside the other: no outline meets, yet they overlap.
        let inner = square(40, 40, 60, 60);
        assert_eq!(distance(&a, &inner).unwrap().nm, 0);
        assert_eq!(distance(&inner, &a).unwrap().nm, 0);
        assert_eq!(contains(&a, p(50, 50)), Verdict::Yes);
        assert_eq!(contains(&a, p(100, 50)), Verdict::Yes);
        assert_eq!(contains(&a, p(101, 50)), Verdict::No);
    }

    #[test]
    fn round_pens_and_discs() {
        // A trace 200 wide from (0, 0) to (1000, 0), and a disc of radius
        // 50 centred 300 above its middle: 300 - 100 - 50.
        let t = Body::stroke(p(0, 0), p(1000, 0), 200);
        let c = disc(p(500, 300), 50);
        let d = distance(&t, &c).unwrap();
        assert_eq!((d.nm, d.exact), (150, true));
        assert_eq!((d.a, d.b), (p(500, 100), p(500, 250)));
        assert_eq!(within(&t, &c, 150), Verdict::Yes);
        assert_eq!(closer(&t, &c, 150), Verdict::No);
        // An odd width: 101 wide reaches 50.5.
        let u = Body::stroke(p(0, 0), p(1000, 0), 101);
        let e = Body::point(p(500, 60));
        let d = distance(&u, &e).unwrap();
        // 9.5 rounds to the even 10.
        assert_eq!((d.nm, d.exact), (10, false));
        assert_eq!(d.pm, 9_500);
        assert_eq!(within(&u, &e, 9), Verdict::No);
        assert_eq!(within(&u, &e, 10), Verdict::Yes);
        // Overlapping pens touch.
        assert_eq!(
            touches(&t, &Body::stroke(p(500, 150), p(500, 400), 120)),
            Verdict::Yes
        );
    }

    /// Where an outline begins (a circle's due east, a square's corner)
    /// may be its nearest point: `None` before ryueda 27.D.
    #[test]
    fn the_point_an_outline_begins_at_may_be_the_nearest() {
        let c = disc(p(0, 0), 1_000);
        for (x, y) in [(1_500, 0), (0, 1_500), (-1_500, 0), (0, -1_500)] {
            let d = distance(&Body::point(p(x, y)), &c).unwrap();
            assert_eq!((d.nm, d.exact), (500, true), "{x},{y}");
        }
        // Two discs, one's start facing the other's: turned about.
        for x in [-2_500, 2_500] {
            let d = distance(&c, &disc(p(x, 0), 1_000)).unwrap();
            assert_eq!((d.nm, d.exact), (500, true), "{x}");
        }
        let a = square(0, 0, 100, 100);
        for (x, y) in [(-30, -40), (130, -40), (130, 140), (-30, 140)] {
            let d = distance(&a, &Body::point(p(x, y))).unwrap();
            assert_eq!((d.nm, d.exact), (50, true), "{x},{y}");
            let e = distance(&a, &square(x, y, x + 1, y + 1)).unwrap();
            assert!(e.nm <= 50, "{x},{y}");
        }
    }

    #[test]
    fn irrational_distances_round_to_the_nanometre() {
        // From (0, 0) to (1, 1): √2 = 1.414, rounds to 1, not exact.
        let d = distance(&Body::point(p(0, 0)), &Body::point(p(1, 1))).unwrap();
        assert_eq!((d.nm, d.exact, d.pm), (1, false, 1_414));
        // A point 1000 from a circle's centre of radius 300·√2 (r² =
        // 180000): 575.735 to the circle.
        let c = Body::new(
            vec![Solid::Thick {
                core: Core::Arc(core::ArcP::new(Arc {
                    start: p(300, 300),
                    end: p(300, 300),
                    centre: p(0, 0),
                    dir: Dir::Ccw,
                })),
                w: 0,
            }],
            0,
        );
        let d = distance(&c, &Body::point(p(1000, 0))).unwrap();
        assert_eq!((d.nm, d.exact, d.pm), (576, false, 575_736));
    }

    /// #2791: a distance a hair off a whole nanometre never reads as it,
    /// and is on the side it is on.
    #[test]
    fn digits_below_a_nanometre_keep_their_side() {
        // 158 off a line 150,000 long is 83 pm over it; 1 off one of
        // 1,000,000 is less than a picometre over, and still over.
        let d = distance(&Body::point(p(0, 0)), &Body::point(p(150_000, 158))).unwrap();
        assert_eq!((d.nm, d.exact, d.pm), (150_000, false, 150_000_083));
        let d = distance(&Body::point(p(0, 0)), &Body::point(p(1_000_000, 1))).unwrap();
        assert_eq!((d.nm, d.exact, d.pm), (1_000_000, false, 1_000_000_001));
    }
}
