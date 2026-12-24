//! Creepage (ryueda 16.F): the shortest path over a layer's surface
//! between two sets of copper that goes round the board's openings
//! (cut-outs and slots), product-neutral.
//!
//! The path's corners are the obstacles' convex vertices, so the search
//! is a visibility graph over them: the first leg from `a`'s nearest
//! point, the last to `b`'s, and every leg kept off the obstacles'
//! insides (running along an edge is allowed: creepage follows a slot's
//! wall). Visibility is decided exactly on integer coordinates; lengths
//! are f64 from `ryu_math::sqrt`, summed in a fixed order, so a path's
//! length is the same bits on every platform and thread count.

use ryu_board::geom::{Nm, Point, Rect};

/// A creepage path: its length rounded once to the nanometre and its
/// vertices, from `a` to `b`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Path {
    pub length_nm: Nm,
    pub points: Vec<Point>,
}

fn orient(a: Point, b: Point, c: Point) -> i128 {
    b.minus(a).cross(c.minus(a))
}

fn len(a: Point, b: Point) -> f64 {
    ryu_math::sqrt(b.minus(a).len2() as f64)
}

/// The nearest point of segment `s t` to `p`, rounded to the nanometre.
fn nearest_on(s: Point, t: Point, p: Point) -> Point {
    let u = t.minus(s);
    let l = u.len2();
    if l == 0 {
        return s;
    }
    let k = u.dot(p.minus(s));
    if k <= 0 {
        return s;
    }
    if k >= l {
        return t;
    }
    let f = k as f64 / l as f64;
    Point::new(
        s.x + (f * u.0 as f64).round() as i64,
        s.y + (f * u.1 as f64).round() as i64,
    )
}

/// The closest points of segments `a b` and `c d`.
fn closest(a: Point, b: Point, c: Point, d: Point) -> (Point, Point) {
    // Crossing segments meet: the crossing's nearest vertex pair is no
    // further than any other, within rounding; candidates are each end
    // against the other segment.
    let mut best = (a, nearest_on(c, d, a));
    let mut bd = best.0.minus(best.1).len2();
    for (p, q) in [
        (b, nearest_on(c, d, b)),
        (nearest_on(a, b, c), c),
        (nearest_on(a, b, d), d),
    ] {
        let x = p.minus(q).len2();
        if x < bd {
            best = (p, q);
            bd = x;
        }
    }
    best
}

fn edges(rings: &[Vec<Point>]) -> impl Iterator<Item = (Point, Point)> + '_ {
    rings
        .iter()
        .flat_map(|r| (0..r.len()).map(move |k| (r[k], r[(k + 1) % r.len()])))
}

fn bounds(rings: &[Vec<Point>]) -> Option<Rect> {
    let mut it = rings.iter().flatten();
    let first = *it.next()?;
    Some(it.fold(Rect::of_point(first), |b, &p| b.with(p)))
}

fn grown(r: Rect, d: Nm) -> Rect {
    Rect::new(
        Point::new(r.min.x - d, r.min.y - d),
        Point::new(r.max.x + d, r.max.y + d),
    )
}

fn meets(a: Rect, b: Rect) -> bool {
    a.min.x <= b.max.x && b.min.x <= a.max.x && a.min.y <= b.max.y && b.min.y <= a.max.y
}

/// Whether `p` lies strictly inside the ring (on it is outside).
fn inside(r: &[Point], p: Point) -> bool {
    let n = r.len();
    let mut w = 0;
    for k in 0..n {
        let (a, b) = (r[k], r[(k + 1) % n]);
        let o = orient(a, b, p);
        if o == 0
            && p.x >= a.x.min(b.x)
            && p.x <= a.x.max(b.x)
            && p.y >= a.y.min(b.y)
            && p.y <= a.y.max(b.y)
        {
            return false;
        }
        if a.y <= p.y {
            if b.y > p.y && o > 0 {
                w += 1;
            }
        } else if b.y <= p.y && o < 0 {
            w -= 1;
        }
    }
    w != 0
}

/// Whether segment `p q` keeps off every obstacle's inside: it crosses
/// no edge properly, and the points between the obstacle vertices it
/// passes through lie outside them.
fn clear(p: Point, q: Point, obstacles: &[Vec<Point>]) -> bool {
    if p == q {
        return true;
    }
    let mut stops: Vec<i128> = vec![0, p.minus(q).len2()];
    let u = q.minus(p);
    for (a, b) in edges(obstacles) {
        let (o1, o2) = (orient(p, q, a), orient(p, q, b));
        let (o3, o4) = (orient(a, b, p), orient(a, b, q));
        if o1.signum() * o2.signum() < 0 && o3.signum() * o4.signum() < 0 {
            return false;
        }
        // A vertex on the segment splits it.
        for v in [a, b] {
            if orient(p, q, v) == 0 {
                let k = u.dot(v.minus(p));
                if k > 0 && k < u.len2() {
                    stops.push(k);
                }
            }
        }
    }
    stops.sort_unstable();
    stops.dedup();
    let l = u.len2() as f64;
    stops.windows(2).all(|w| {
        let f = (w[0] + w[1]) as f64 / 2.0 / l;
        let m = Point::new(
            p.x + (f * u.0 as f64).round() as i64,
            p.y + (f * u.1 as f64).round() as i64,
        );
        obstacles.iter().all(|r| !inside(r, m))
    })
}

/// The ring's convex vertices (a path bends only there), the ring
/// counterclockwise or clockwise alike: convex where the turn has the
/// ring's own orientation.
fn convex(r: &[Point]) -> impl Iterator<Item = Point> + '_ {
    let n = r.len();
    let area: i128 = (0..n)
        .map(|k| {
            let (a, b) = (r[k], r[(k + 1) % n]);
            a.x as i128 * b.y as i128 - b.x as i128 * a.y as i128
        })
        .sum();
    (0..n).filter_map(move |k| {
        let (a, b, c) = (r[(k + n - 1) % n], r[k], r[(k + 1) % n]);
        let o = orient(a, b, c);
        (o != 0 && o.signum() == area.signum()).then_some(b)
    })
}

/// The nearest point of `rings`' edges to `p` that `p` sees, and its
/// distance; `None` when it sees none of them.
fn nearest_seen(rings: &[Vec<Point>], p: Point, obstacles: &[Vec<Point>]) -> Option<(f64, Point)> {
    let mut cands: Vec<(i128, Point)> = edges(rings)
        .map(|(s, t)| {
            let m = nearest_on(s, t, p);
            (m.minus(p).len2(), m)
        })
        .collect();
    cands.sort_unstable_by_key(|x| (x.0, x.1.x, x.1.y));
    cands
        .into_iter()
        .find(|(_, m)| clear(p, *m, obstacles))
        .map(|(_, m)| (len(p, m), m))
}

/// The shortest path over the surface from `a` to `b` round
/// `obstacles` (each a ring), if one is shorter than `limit`. Obstacles
/// beyond `limit` of both are dropped first.
pub fn creepage(
    a: &[Vec<Point>],
    b: &[Vec<Point>],
    obstacles: &[Vec<Point>],
    limit: Nm,
) -> Option<Path> {
    let (ba, bb) = (bounds(a)?, bounds(b)?);
    let (ga, gb) = (grown(ba, limit), grown(bb, limit));
    let obs: Vec<Vec<Point>> = obstacles
        .iter()
        .filter(|r| r.len() >= 3)
        .filter(|r| bounds(std::slice::from_ref(r)).is_some_and(|x| meets(x, ga) || meets(x, gb)))
        .cloned()
        .collect();
    let mut best: Option<(f64, Vec<Point>)> = None;
    let mut take = |l: f64, pts: Vec<Point>| {
        if l < limit as f64 && best.as_ref().is_none_or(|x| l < x.0) {
            best = Some((l, pts));
        }
    };
    // Straight across: each pair of edges near enough.
    for (s, t) in edges(a) {
        let e = Rect::of_point(s).with(t);
        if !meets(e, gb) {
            continue;
        }
        for (u, v) in edges(b) {
            let (p, q) = closest(s, t, u, v);
            let l = len(p, q);
            if l < limit as f64 && clear(p, q, &obs) {
                take(l, vec![p, q]);
            }
        }
    }
    // Round the obstacles: Dijkstra over their convex vertices, near
    // enough to both.
    let nodes: Vec<Point> = {
        let mut v: Vec<Point> = obs.iter().flat_map(|r| convex(r)).collect();
        v.retain(|p| meets(Rect::of_point(*p), ga) && meets(Rect::of_point(*p), gb));
        v.sort_unstable_by_key(|p| (p.x, p.y));
        v.dedup();
        v
    };
    if !nodes.is_empty() {
        let k = nodes.len();
        let mut dist: Vec<Option<f64>> = vec![None; k];
        let mut from: Vec<Option<(usize, Point)>> = vec![None; k];
        let mut start: Vec<Option<Point>> = vec![None; k];
        for (i, &p) in nodes.iter().enumerate() {
            if let Some((d, m)) = nearest_seen(a, p, &obs) {
                dist[i] = Some(d);
                start[i] = Some(m);
            }
        }
        let mut done = vec![false; k];
        while let Some(u) = (0..k)
            .filter(|&i| !done[i])
            .filter_map(|i| dist[i].map(|d| (d, i)))
            .min_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)))
            .map(|x| x.1)
        {
            done[u] = true;
            let du = dist[u].expect("reached");
            if du >= limit as f64 {
                break;
            }
            for v in 0..k {
                if done[v] {
                    continue;
                }
                let d = du + len(nodes[u], nodes[v]);
                if dist[v].is_none_or(|x| d < x) && clear(nodes[u], nodes[v], &obs) {
                    dist[v] = Some(d);
                    from[v] = Some((u, nodes[u]));
                    start[v] = None;
                }
            }
        }
        for i in 0..k {
            let Some(d) = dist[i] else { continue };
            let Some((e, m)) = nearest_seen(b, nodes[i], &obs) else {
                continue;
            };
            if d + e >= limit as f64 {
                continue;
            }
            // Walk back to the start.
            let mut pts = vec![m, nodes[i]];
            let mut at = i;
            while let Some((p, _)) = from[at] {
                pts.push(nodes[p]);
                at = p;
            }
            match start[at] {
                Some(s) => pts.push(s),
                None => continue,
            }
            pts.reverse();
            take(d + e, pts);
        }
    }
    best.map(|(l, points)| Path {
        length_nm: l.round() as Nm,
        points,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MM: Nm = 1_000_000;

    fn rect(x0: Nm, y0: Nm, x1: Nm, y1: Nm) -> Vec<Point> {
        vec![
            Point::new(x0, y0),
            Point::new(x1, y0),
            Point::new(x1, y1),
            Point::new(x0, y1),
        ]
    }

    #[test]
    fn with_no_obstacle_creepage_is_the_distance() {
        let a = [rect(0, 0, MM, MM)];
        let b = [rect(3 * MM, 0, 4 * MM, MM)];
        let p = creepage(&a, &b, &[], 10 * MM).unwrap();
        assert_eq!(p.length_nm, 2 * MM);
        assert_eq!(p.points.len(), 2);
    }

    /// A 0.5 mm slot from y = -3 mm to 3 mm between pads 2 mm apart: the
    /// path goes round its nearer end.
    #[test]
    fn a_slot_between_makes_the_path_go_round() {
        let a = [rect(0, 0, MM, MM)];
        let b = [rect(3 * MM, 0, 4 * MM, MM)];
        let slot = rect(1_750_000, -3 * MM, 2_250_000, 3 * MM);
        let p = creepage(&a, &b, std::slice::from_ref(&slot), 20 * MM).unwrap();
        // From (1, 1) to the slot's corner (1.75, 3), along its top to
        // (2.25, 3), down to (3, 1): two legs of √(0.75² + 2²) mm and
        // 0.5 mm.
        let leg = ryu_math::sqrt(0.75 * 0.75 + 4.0) * MM as f64;
        assert_eq!(p.length_nm, (2.0 * leg + 500_000.0).round() as Nm, "{p:?}");
        assert_eq!(
            p.points,
            [
                Point::new(MM, MM),
                Point::new(1_750_000, 3 * MM),
                Point::new(2_250_000, 3 * MM),
                Point::new(3 * MM, MM)
            ]
        );
    }

    /// Creepage runs along a slot's edge: a pad flush with the slot's
    /// wall reaches the other end along it.
    #[test]
    fn a_path_along_a_slots_edge_is_allowed() {
        // The slot's top edge is flush with the pads' tops: the path runs
        // along it.
        let slot = rect(2 * MM, -2 * MM, 3 * MM, MM);
        let a = [rect(0, 0, MM, MM)];
        let b = [rect(4 * MM, 0, 5 * MM, MM)];
        let p = creepage(&a, &b, std::slice::from_ref(&slot), 10 * MM).unwrap();
        assert_eq!(p.length_nm, 3 * MM);
    }

    #[test]
    fn none_past_the_limit() {
        let a = [rect(0, 0, MM, MM)];
        let b = [rect(3 * MM, 0, 4 * MM, MM)];
        assert!(creepage(&a, &b, &[], 2 * MM).is_none());
        assert!(creepage(&a, &b, &[], 2 * MM + 1).is_some());
        let slot = rect(1_750_000, -3 * MM, 2_250_000, 3 * MM);
        assert!(creepage(&a, &b, std::slice::from_ref(&slot), 4 * MM).is_none());
    }

    /// 64 seeds: creepage is never shorter than the straight distance,
    /// and the same either way round.
    #[test]
    fn creepage_is_never_shorter_than_clearance_and_is_symmetric() {
        let mut s: u64 = 0x16f;
        let mut next = |m: i64| {
            s = s
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((s >> 33) % m as u64) as i64
        };
        for _ in 0..64 {
            let a = [rect(0, 0, MM, MM)];
            let bx = 2 * MM + next(4 * MM);
            let b = [rect(bx, next(2 * MM), bx + MM, 2 * MM + 1 + next(MM))];
            let sx = MM + 200_000 + next((bx - MM - 600_000).max(1));
            let slot = rect(sx, -next(2 * MM), sx + 300_000, MM + next(3 * MM));
            let obs = std::slice::from_ref(&slot);
            let limit = 30 * MM;
            let free = creepage(&a, &b, &[], limit).unwrap();
            let p = creepage(&a, &b, obs, limit).unwrap();
            let q = creepage(&b, &a, obs, limit).unwrap();
            assert!(p.length_nm >= free.length_nm, "{p:?} {free:?}");
            assert!((p.length_nm - q.length_nm).abs() <= 1, "{p:?} {q:?}");
        }
    }
}
