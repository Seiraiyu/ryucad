//! Smoothing (design 1036): collinear points go, and a right angle is cut
//! by a 45° chord where the caller says the cut is legal. In path order,
//! the first legal cut kept, never revisited; points the caller keeps
//! (waypoints, vias) are never moved.

use ryu_board::geom::{Point, orient};

fn between(a: Point, m: Point, b: Point) -> bool {
    orient(a, m, b) == 0 && (m.x - a.x) * (m.x - b.x) <= 0 && (m.y - a.y) * (m.y - b.y) <= 0
}

/// `pts` smoothed; `keep` are indices into `pts` that stay; `legal`
/// judges a changed window of the path.
pub fn smooth(pts: &[Point], keep: &[usize], legal: impl Fn(&[Point]) -> bool) -> Vec<Point> {
    // Collinear points that aren't kept go.
    let mut out: Vec<(Point, bool)> = Vec::with_capacity(pts.len());
    for (i, p) in pts.iter().enumerate() {
        let kept = keep.contains(&i) || i == 0 || i == pts.len() - 1;
        if let Some(&(last, _)) = out.last()
            && last == *p
        {
            if kept {
                out.last_mut().expect("a point").1 = true;
            }
            continue;
        }
        out.push((*p, kept));
        while out.len() >= 3 {
            let n = out.len();
            let (a, (m, mk), b) = (out[n - 3].0, out[n - 2], out[n - 1].0);
            if !mk && between(a, m, b) {
                out.remove(n - 2);
            } else {
                break;
            }
        }
    }
    // Right angles cut by a 45° chord.
    let mut i = 1;
    while i + 1 < out.len() {
        let (a, (c, ck), b) = (out[i - 1].0, out[i], out[i + 1].0);
        let (u, v) = ((c.x - a.x, c.y - a.y), (b.x - c.x, b.y - c.y));
        let axis = |d: (i64, i64)| d.0 == 0 || d.1 == 0;
        let right = axis(u) && axis(v) && u.0 * v.0 + u.1 * v.1 == 0;
        if ck || !right {
            i += 1;
            continue;
        }
        let lu = u.0.abs().max(u.1.abs());
        let lv = v.0.abs().max(v.1.abs());
        // Leave room for a corner at a far end that isn't the path's end.
        let lu = if i - 1 == 0 { lu } else { lu / 2 };
        let lv = if i + 1 == out.len() - 1 { lv } else { lv / 2 };
        let k = lu.min(lv);
        if k == 0 {
            i += 1;
            continue;
        }
        let p = Point::new(c.x - u.0.signum() * k, c.y - u.1.signum() * k);
        let q = Point::new(c.x + v.0.signum() * k, c.y + v.1.signum() * k);
        let window = [a, p, q, b];
        if legal(&window) {
            out.splice(i..=i, [(p, false), (q, false)]);
            i += 2;
        } else {
            i += 1;
        }
    }
    let mut pts: Vec<Point> = out.into_iter().map(|(p, _)| p).collect();
    pts.dedup();
    pts
}

/// [`smooth`] for a route of right angles (ryueda 27.D, #2002): corners
/// stay square, and a jog goes where it isn't needed: three segments
/// become two, turning at one of their box's other corners, where that is
/// legal and doesn't double back. In path order, the first legal one
/// taken, until none is left.
pub fn square(pts: &[Point], keep: &[usize], legal: impl Fn(&[Point]) -> bool) -> Vec<Point> {
    let kept: Vec<Point> = keep.iter().map(|&i| pts[i]).collect();
    // Collinear points that aren't kept go, as `smooth` drops them.
    let tidy = |pts: Vec<Point>| {
        let mut out: Vec<Point> = Vec::with_capacity(pts.len());
        for p in pts {
            if out.last() == Some(&p) {
                continue;
            }
            while let [.., a, m] = out[..]
                && !kept.contains(&m)
                && between(a, m, p)
            {
                out.pop();
            }
            out.push(p);
        }
        out
    };
    let back = |a: Point, m: Point, b: Point| orient(a, m, b) == 0 && !between(a, m, b);
    let mut out = tidy(pts.to_vec());
    'again: loop {
        for i in 0..out.len().saturating_sub(3) {
            let (a, b) = (out[i], out[i + 3]);
            if kept.contains(&out[i + 1]) || kept.contains(&out[i + 2]) {
                continue;
            }
            for m in [Point::new(b.x, a.y), Point::new(a.x, b.y)] {
                let doubles = (i > 0 && back(out[i - 1], a, m))
                    || (i + 4 < out.len() && back(m, b, out[i + 4]));
                if doubles || !legal(&[a, m, b]) {
                    continue;
                }
                out.splice(i + 1..i + 3, [m]);
                out = tidy(out);
                continue 'again;
            }
        }
        return out;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ryu_board::geom::Point as P;

    #[test]
    fn collinear_points_go_and_a_right_angle_is_cut_where_legal() {
        let pts = vec![P::new(0, 0), P::new(5, 0), P::new(10, 0), P::new(10, 10)];
        let out = smooth(&pts, &[], |_| true);
        assert!(!out.contains(&P::new(5, 0)), "{out:?}");
        assert!(
            out.windows(2).all(|w| crate::leg::octilinear(w[0], w[1])),
            "{out:?}"
        );
        assert!(!out.contains(&P::new(10, 0)), "the corner is cut: {out:?}");
        assert_eq!(
            (out[0], *out.last().unwrap()),
            (P::new(0, 0), P::new(10, 10))
        );
        let kept = smooth(&pts, &[2], |_| true);
        assert!(kept.contains(&P::new(10, 0)));
        // Of right angles, the corner stays (ryueda 27.D).
        let corner = [P::new(0, 0), P::new(10, 0), P::new(10, 10)];
        assert_eq!(square(&pts, &[], |_| true), corner);
        let none = smooth(&pts, &[], |_| false);
        assert_eq!(none, [P::new(0, 0), P::new(10, 0), P::new(10, 10)]);
    }
    /// ryueda 27.D (#2002): a needless jog goes where the turn that takes
    /// its place is legal, a kept point's never, and nothing doubles back.
    #[test]
    fn a_needless_jog_goes_and_every_corner_stays_square() {
        let jog = [P::new(0, 0), P::new(4, 0), P::new(4, 3), P::new(10, 3)];
        let one = [P::new(0, 0), P::new(10, 0), P::new(10, 3)];
        assert_eq!(square(&jog, &[], |_| true), one);
        let other = [P::new(0, 0), P::new(0, 3), P::new(10, 3)];
        let low = |w: &[P]| w[1].x == 0;
        assert_eq!(square(&jog, &[], low), other);
        assert_eq!(square(&jog, &[2], |_| true), jog);
        assert_eq!(square(&jog, &[], |_| false), jog);
        // Round three sides of a box: its last corner would double back on
        // the way in, and going straight isn't legal.
        let round = [
            P::new(0, 0),
            P::new(0, 5),
            P::new(8, 5),
            P::new(8, 0),
            P::new(12, 0),
        ];
        let blocked = |w: &[P]| w.iter().all(|p| p.y >= 5);
        assert_eq!(square(&round, &[], blocked), round);
    }
}
