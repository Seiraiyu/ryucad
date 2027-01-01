//! Meanders (design 1036, ryueda 8.C): one straight segment replaced by
//! trombones of a given amplitude and spacing, fitted from its start:
//! whole bumps first, then the last bump's amplitude found by bisection
//! on the measured length and the nearest of its neighbours taken, so the
//! result lands within [`LANDING_NM`] of the target.
//! Corners as the caller's route had them: square, cut at 45°, or arcs.
//! Tuning never shoves: the caller says what is legal in free space.

use ryu_board::geom::{Edge, Nm, Point};

use crate::leg::Corners;

/// Which side of the segment the bumps stand on, looking along it.
/// How close a fit lands to its target. Every point is rounded to the
/// nanometre, so a bump's length moves in steps of a few nanometres as
/// its amplitude does (up to 7 nm per nanometre of amplitude on the
/// fuzzer's off-axis segments); the nearest is at most half a step away.
pub const LANDING_NM: i64 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    /// Alternately left and right, the first left.
    Both,
}

#[derive(Clone, Copy, Debug)]
pub struct Tune {
    /// The segment, from `a` to `b`.
    pub a: Point,
    pub b: Point,
    pub width: Nm,
    pub amplitude: Nm,
    /// Between a bump's two legs, and between bumps.
    pub spacing: Nm,
    pub side: Side,
    /// The length to add.
    pub extra: i64,
    pub corners: Corners,
    pub radius: Nm,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fitted {
    pub pts: Vec<Point>,
    pub ops: Vec<crate::corner::Op>,
    pub edges: Vec<Edge>,
    pub bumps: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unfit<B = ()> {
    /// Bump `at` isn't legal; the bumps before it add `available`. `by`
    /// is what the legality judgement named (ryueda 15.E, #1265).
    NoRoom { at: usize, available: i64, by: B },
    /// Every bump that fits adds only `reached`.
    Short { reached: i64 },
}

fn round(v: f64) -> i64 {
    if v < 0.0 {
        -((-v + 0.5) as i64)
    } else {
        (v + 0.5) as i64
    }
}

fn unit(a: Point, b: Point) -> (f64, f64) {
    let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
    let l = ryu_math::sqrt(dx * dx + dy * dy);
    (dx / l, dy / l)
}

/// The segment's points with bumps of `amps` (one amplitude each), as
/// square corners.
fn square(t: &Tune, amps: &[Nm]) -> Vec<Point> {
    let (ux, uy) = unit(t.a, t.b);
    let s = t.spacing as f64;
    let at = |along: f64, out: f64| {
        Point::new(
            t.a.x + round(ux * along - uy * out),
            t.a.y + round(uy * along + ux * out),
        )
    };
    let mut pts = vec![t.a];
    for (k, &amp) in amps.iter().enumerate() {
        let sign = match t.side {
            Side::Left => 1.0,
            Side::Right => -1.0,
            Side::Both => {
                if k % 2 == 0 {
                    1.0
                } else {
                    -1.0
                }
            }
        };
        let x0 = s / 2.0 + 2.0 * s * k as f64;
        let h = sign * amp as f64;
        pts.extend([at(x0, 0.0), at(x0, h), at(x0 + s, h), at(x0 + s, 0.0)]);
    }
    pts.push(t.b);
    pts.dedup();
    pts
}

/// The points cornered as asked: 45° cuts of a quarter of the bump's
/// shorter side, or tangent arcs of `radius` (at most half the spacing
/// and half the amplitude), or square. Each corner's cut or radius is
/// also at most half of each leg it joins, so a lower last bump changes
/// only its own corners and the length grows with its amplitude.
fn cornered(t: &Tune, pts: &[Point]) -> (Vec<Point>, Vec<crate::corner::Op>) {
    let len = |a: Point, b: Point| {
        let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
        ryu_math::sqrt(dx * dx + dy * dy)
    };
    let room = |i: usize| len(pts[i - 1], pts[i]).min(len(pts[i], pts[i + 1])) / 2.0;
    match t.corners {
        Corners::Arc => {
            let r = t.radius.min(t.spacing / 2).min(t.amplitude / 2).max(1);
            let ops = crate::corner::rounded_ops_by(pts, |i| {
                if i == 0 || i + 1 >= pts.len() {
                    r
                } else {
                    // 2 nm inside the room: off an axis, rounded points
                    // turn a hair off 90°, and a tangent a fraction over
                    // the room would leave the corner sharp.
                    r.min(room(i) as i64 - 2).max(1)
                }
            });
            (pts.to_vec(), ops)
        }
        Corners::Deg45 => {
            let c = (t.spacing.min(t.amplitude) / 4).max(1) as f64;
            let mut out = vec![pts[0]];
            for i in 1..pts.len() - 1 {
                let (p, q, r) = (pts[i - 1], pts[i], pts[i + 1]);
                let ci = c.min(room(i));
                let toward = |to: Point| {
                    let u = unit(q, to);
                    Point::new(q.x + round(u.0 * ci), q.y + round(u.1 * ci))
                };
                out.push(toward(p));
                out.push(toward(r));
            }
            // Where two cuts meet at the middle of a leg, rounding leaves
            // them a nanometre or two apart, either way: one point, or the
            // path turns back on itself, an acute corner (#1883).
            let met = |a: Point, b: Point| (a.x - b.x).abs() <= 2 && (a.y - b.y).abs() <= 2;
            out.dedup_by(|b, a| met(*a, *b));
            let end = *pts.last().expect("points");
            while out.len() > 1 && met(out[out.len() - 1], end) {
                out.pop();
            }
            out.push(end);
            let ops = crate::corner::lines(&out);
            (out, ops)
        }
        _ => (pts.to_vec(), crate::corner::lines(pts)),
    }
}

fn build(t: &Tune, amps: &[Nm]) -> Fitted {
    let sq = square(t, amps);
    let (pts, ops) = cornered(t, &sq);
    let edges = crate::corner::edges(pts[0], &ops);
    Fitted {
        pts,
        ops,
        edges,
        bumps: amps.len(),
    }
}

fn added(t: &Tune, f: &Fitted) -> i64 {
    crate::length::edges(&f.edges) - crate::length::edges(&[Edge::line(t.a, t.b)])
}

/// The meanders that add `t.extra`, each bump judged by `legal` (given
/// the whole new path so far) before the next is tried.
pub fn fit(t: &Tune, legal: impl Fn(&[Point]) -> bool) -> Result<Fitted, Unfit> {
    fit_by(t, |pts| if legal(pts) { Ok(()) } else { Err(()) })
}

/// [`fit`], with `legal` naming what makes a path illegal (ryueda 15.E,
/// #1265): the first bump it refuses ends the fit as
/// [`Unfit::NoRoom`] carrying that name.
pub fn fit_by<B>(t: &Tune, legal: impl Fn(&[Point]) -> Result<(), B>) -> Result<Fitted, Unfit<B>> {
    let (dx, dy) = ((t.b.x - t.a.x) as f64, (t.b.y - t.a.y) as f64);
    let l = ryu_math::sqrt(dx * dx + dy * dy);
    let s = t.spacing as f64;
    let max = if l > s {
        ((l - s) / (2.0 * s)) as usize
    } else {
        0
    };
    let mut amps: Vec<Nm> = Vec::new();
    let mut have = 0;
    for k in 0..max {
        amps.push(t.amplitude);
        let f = build(t, &amps);
        if let Err(by) = legal(&f.pts) {
            return Err(Unfit::NoRoom {
                at: k,
                available: have,
                by,
            });
        }
        let now = added(t, &f);
        if now >= t.extra {
            // Too far: the last bump's amplitude by bisection (a taller
            // bump is never shorter, so this settles in a few dozen steps).
            let set = |amps: &mut Vec<Nm>, a: Nm| *amps.last_mut().expect("a bump") = a;
            let (mut lo, mut hi) = (0, t.amplitude);
            while hi - lo > 1 {
                let m = (lo + hi) / 2;
                set(&mut amps, m);
                if added(t, &build(t, &amps)) >= t.extra {
                    hi = m;
                } else {
                    lo = m;
                }
            }
            // The nearest of the amplitudes round the bisection's: the
            // length moves in rounded steps, not smoothly.
            let mut best = (i64::MAX, hi);
            for a in (lo - 8).max(0)..=(hi + 8).min(t.amplitude) {
                set(&mut amps, a);
                let d = (added(t, &build(t, &amps)) - t.extra).abs();
                if d < best.0 {
                    best = (d, a);
                }
            }
            set(&mut amps, best.1);
            if *amps.last().expect("a bump") == 0 {
                amps.pop();
            }
            return Ok(build(t, &amps));
        }
        have = now;
    }
    Err(Unfit::Short { reached: have })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ryu_board::geom::Point as P;

    fn ask(extra: i64, side: Side, corners: Corners) -> Tune {
        Tune {
            a: P::new(0, 0),
            b: P::new(10_000_000, 0),
            width: 200_000,
            amplitude: 600_000,
            spacing: 400_000,
            side,
            extra,
            corners,
            radius: 100_000,
        }
    }

    fn got(t: &Tune, f: &Fitted) -> i64 {
        added(t, f)
    }

    #[test]
    fn whole_meanders_then_a_shorter_last_land_on_the_target() {
        for corners in [Corners::Deg90, Corners::Deg45, Corners::Arc] {
            for extra in [1_200_000, 2_000_000, 3_333_333] {
                let t = ask(extra, Side::Left, corners);
                let f = fit(&t, |_| true).unwrap();
                assert!(
                    (got(&t, &f) - extra).abs() <= LANDING_NM,
                    "{corners:?} {extra}: added {}",
                    got(&t, &f)
                );
                assert_eq!(f.pts[0], t.a);
                assert_eq!(*f.pts.last().unwrap(), t.b);
                assert!(f.pts.iter().all(|p| p.y >= 0), "left only");
            }
        }
    }

    #[test]
    fn a_diagonal_segment_lands_too() {
        let mut t = ask(2_500_000, Side::Right, Corners::Deg45);
        t.b = P::new(7_071_068, 7_071_068);
        let f = fit(&t, |_| true).unwrap();
        assert!(
            (got(&t, &f) - t.extra).abs() <= LANDING_NM,
            "{}",
            got(&t, &f)
        );
    }

    /// The fuzzer's crash-5c0f3093 (ryueda 8.C): arcs on a low bump of an
    /// off-axis segment.
    #[test]
    fn a_low_arc_bump_on_an_off_axis_segment_lands() {
        let t = Tune {
            a: P::new(1_900_000, 3_200_000),
            b: P::new(100_000, 8_000_000),
            width: 164_000,
            amplitude: 100_000,
            spacing: 540_000,
            side: Side::Right,
            extra: 300_000,
            corners: Corners::Arc,
            radius: 100_000,
        };
        // Added length grows with the last bump's amplitude, no jumps.
        let mut last = 0;
        for a in (0..=100_000).step_by(2_000) {
            let now = added(&t, &build(&t, &[100_000, a]));
            assert!(now >= last, "{a}: {now} after {last}");
            last = now;
        }
        let f = fit(&t, |_| true).unwrap();
        assert!(
            (got(&t, &f) - t.extra).abs() <= LANDING_NM,
            "added {}",
            got(&t, &f)
        );
    }

    /// The fuzzer's crash-6fdd886c: 45° cuts on a low last bump of an
    /// off-axis segment, a small extra.
    #[test]
    fn a_small_extra_with_cut_corners_lands() {
        let t = Tune {
            a: P::new(1_600_000, 3_200_000),
            b: P::new(14_400_000, 9_600_000),
            width: 143_000,
            amplitude: 740_000,
            spacing: 460_000,
            side: Side::Right,
            extra: 50_000,
            corners: Corners::Deg45,
            radius: 100_000,
        };
        let f = fit(&t, |_| true).unwrap();
        assert!(
            (got(&t, &f) - t.extra).abs() <= LANDING_NM,
            "added {}",
            got(&t, &f)
        );
    }

    /// #1883: a last bump under a micrometre high never doubles back on
    /// itself, whatever its height rounds to.
    #[test]
    fn a_low_last_bump_never_turns_back() {
        for b in [P::new(8_000_000, 0), P::new(6_400_000, 3_100_000)] {
            for extra in (300..340).chain(600_000..600_040) {
                let t = Tune {
                    a: P::new(0, 0),
                    b,
                    width: 150_000,
                    amplitude: 300_000,
                    spacing: 300_000,
                    side: Side::Left,
                    extra,
                    corners: Corners::Deg45,
                    radius: 100_000,
                };
                let f = fit(&t, |_| true).unwrap();
                for w in f.pts.windows(3) {
                    let (u, v) = (
                        (w[1].x - w[0].x, w[1].y - w[0].y),
                        (w[2].x - w[1].x, w[2].y - w[1].y),
                    );
                    let dot = i128::from(u.0) * i128::from(v.0) + i128::from(u.1) * i128::from(v.1);
                    assert!(dot >= 0, "{extra}: {w:?}");
                }
            }
        }
    }

    #[test]
    fn both_sides_alternate() {
        let f = fit(&ask(2_400_000, Side::Both, Corners::Deg90), |_| true).unwrap();
        assert!(f.pts.iter().any(|p| p.y > 0) && f.pts.iter().any(|p| p.y < 0));
    }

    #[test]
    fn a_target_past_the_segment_is_short() {
        // 10 mm holds 12 whole bumps of 1.2 mm: 14.4 mm at most.
        match fit(&ask(20_000_000, Side::Left, Corners::Deg90), |_| true) {
            Err(Unfit::Short { reached }) => assert_eq!(reached, 14_400_000),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_blocked_bump_stops_the_fit_with_what_came_before() {
        // A bump past x = 3 mm is illegal (points off the line, y > 0).
        let r = fit(&ask(5_000_000, Side::Left, Corners::Deg90), |pts| {
            pts.iter().all(|p| p.y == 0 || p.x <= 3_000_000)
        });
        match r {
            Err(Unfit::NoRoom { at, available, .. }) => {
                assert_eq!((at, available), (4, 4 * 1_200_000))
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn no_room_names_the_obstacle() {
        // The same wall, named: the fit answers what stopped it.
        let r = fit_by(&ask(5_000_000, Side::Left, Corners::Deg90), |pts| {
            if pts.iter().all(|p| p.y == 0 || p.x <= 3_000_000) {
                Ok(())
            } else {
                Err("wall")
            }
        });
        match r {
            Err(Unfit::NoRoom { at, available, by }) => {
                assert_eq!((at, available, by), (4, 4 * 1_200_000, "wall"))
            }
            other => panic!("{other:?}"),
        }
    }
}
