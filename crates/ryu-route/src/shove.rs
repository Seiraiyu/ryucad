//! Push and shove (design 1036, ryueda 8.B): movable copper that new
//! copper comes too near is pushed aside on the side it already lies on.
//! A track goes round the new copper's hull, its ends kept; a via moves
//! the least, its tracks following; whatever moved is placed in turn,
//! through a queue ordered by step and key, within caps. Every push is
//! checked exactly; the caller's DRC judges the result again.

use ryu_board::geom::{Nm, Point, orient};
use ryu_copper::measure::{self, Body, Verdict};
use ryu_copper::poly::{self, FillRule, Rings};

use crate::hull;
use crate::walk::{MAX_SPLICES, Refusal, detour};
use crate::world::Placing;

/// What pushes: copper on one layer as segments of a half width (a via's
/// disc is one segment of no length), and its exact body.
#[derive(Clone, Debug)]
pub struct Pusher {
    pub net: u32,
    pub layer: usize,
    pub segs: Vec<(Point, Point)>,
    pub half: Nm,
    pub body: Body,
    pub what: Placing,
}

/// Whether two closed segments share a point, exactly.
pub(crate) fn meet(a: Point, b: Point, c: Point, d: Point) -> bool {
    let (d1, d2) = (orient(a, b, c).signum(), orient(a, b, d).signum());
    let (d3, d4) = (orient(c, d, a).signum(), orient(c, d, b).signum());
    if d1 * d2 < 0 && d3 * d4 < 0 {
        return true;
    }
    let on = |p: Point, q: Point, r: Point| {
        orient(p, q, r) == 0
            && (p.x.min(q.x)..=p.x.max(q.x)).contains(&r.x)
            && (p.y.min(q.y)..=p.y.max(q.y)).contains(&r.y)
    };
    on(a, b, c) || on(a, b, d) || on(c, d, a) || on(c, d, b)
}

/// Strictly inside a simple counterclockwise ring (winding number,
/// exact): a point on it is outside, as the ring is already grown past
/// what it must keep clear of.
fn inside_ring(ring: &[Point], q: Point) -> bool {
    let n = ring.len();
    let mut wn = 0i32;
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        let o = orient(a, b, q);
        if o == 0
            && (a.x.min(b.x)..=a.x.max(b.x)).contains(&q.x)
            && (a.y.min(b.y)..=a.y.max(b.y)).contains(&q.y)
        {
            return false;
        }
        if a.y <= q.y {
            if b.y > q.y && o > 0 {
                wn += 1;
            }
        } else if b.y <= q.y && o < 0 {
            wn -= 1;
        }
    }
    wn != 0
}

/// Track `key` (corner points `pts`, width `w`) pushed clear of `p` by
/// `need` on the side it lies on, its ends kept; `pts` itself when it is
/// already clear.
pub fn track<K: Clone>(
    key: &K,
    pts: &[Point],
    w: Nm,
    p: &Pusher,
    need: Nm,
) -> Result<Vec<Point>, Refusal<K>> {
    let stroke = |a: Point, b: Point| Body::stroke(a, b, w);
    let hits = |a: Point, b: Point| measure::closer(&stroke(a, b), &p.body, need) != Verdict::No;
    if !pts.windows(2).any(|s| hits(s[0], s[1])) {
        return Ok(pts.to_vec());
    }
    for s in pts.windows(2) {
        if p.segs.iter().any(|&(c, d)| meet(s[0], s[1], c, d)) {
            return Err(Refusal::Crosses { by: key.clone() });
        }
    }
    // One ring round the pusher's parts the track comes near: the union
    // of their segments' hulls, grown by the need, both half widths and
    // 3 nm (the crossing points' rounding and the corners' cut).
    let g = need + p.half + w / 2 + w % 2 + 3;
    let near: Vec<(Point, Point)> = p
        .segs
        .iter()
        .copied()
        .filter(|&(c, d)| {
            let part = Body::stroke(c, d, 2 * p.half);
            pts.windows(2)
                .any(|s| measure::closer(&stroke(s[0], s[1]), &part, need) != Verdict::No)
        })
        .collect();
    if near.is_empty() {
        return Err(Refusal::Blocked { by: key.clone() });
    }
    let rings = Rings {
        rings: near.iter().map(|&(c, d)| hull::segment(c, d, g)).collect(),
        bound: 0,
    };
    let union = poly::simplify(&rings, FillRule::NonZero);
    let in_union = |q: Point| union.polygons.iter().any(|pg| inside_ring(&pg.outer, q));
    let (first, last) = (pts[0], pts[pts.len() - 1]);
    if in_union(first) || in_union(last) {
        // An end on a pad or a via never moves: nothing bends before it.
        return Err(Refusal::Blocked { by: key.clone() });
    }
    let mut out = vec![first];
    let mut todo: Vec<Point> = pts[1..].iter().rev().copied().collect();
    let mut splices = 0;
    while let Some(b) = todo.pop() {
        let a = *out.last().expect("a start");
        if a == b {
            continue;
        }
        // A corner inside the ring goes: the path is built round it.
        if b != last && in_union(b) {
            continue;
        }
        if !hits(a, b) {
            out.push(b);
            continue;
        }
        let Some([ccw, cw]) = union.polygons.iter().find_map(|pg| detour(a, b, &pg.outer)) else {
            return Err(Refusal::Blocked { by: key.clone() });
        };
        // Its own side: away from the first part of the pusher it nears.
        let (c, d) = near
            .iter()
            .copied()
            .find(|&(c, d)| {
                measure::closer(&stroke(a, b), &Body::stroke(c, d, 2 * p.half), need) != Verdict::No
            })
            .unwrap_or(near[0]);
        let mid = Point::new(c.x + (d.x - c.x) / 2, c.y + (d.y - c.y) / 2);
        let side = match orient(a, b, mid).signum() {
            1 => ccw,
            -1 => cw,
            _ => return Err(Refusal::Crosses { by: key.clone() }),
        };
        splices += 1;
        if splices > MAX_SPLICES {
            return Err(Refusal::Blocked { by: key.clone() });
        }
        todo.push(b);
        for q in side.into_iter().rev() {
            todo.push(q);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ryu_board::geom::Point as P;

    fn pusher(a: P, b: P, w: Nm) -> Pusher {
        Pusher {
            net: 1,
            layer: 0,
            segs: vec![(a, b)],
            half: (w + 1) / 2,
            body: Body::stroke(a, b, w),
            what: Placing::Track,
        }
    }

    fn clear(pts: &[P], w: Nm, p: &Pusher, need: Nm) {
        for s in pts.windows(2) {
            assert_eq!(
                measure::closer(&Body::stroke(s[0], s[1], w), &p.body, need),
                Verdict::No,
                "{s:?}"
            );
        }
    }

    #[test]
    fn a_track_below_the_new_one_is_pushed_down_and_keeps_its_ends() {
        let p = pusher(
            P::new(2_000_000, 300_000),
            P::new(8_000_000, 300_000),
            200_000,
        );
        let t = [P::new(0, 0), P::new(10_000_000, 0)];
        let got = track(&7u32, &t, 200_000, &p, 150_000).unwrap();
        assert_eq!((got[0], *got.last().unwrap()), (t[0], t[1]));
        assert!(got.iter().all(|q| q.y <= 0), "pushed away, below: {got:?}");
        assert!(got.len() > 2);
        clear(&got, 200_000, &p, 150_000);
    }

    #[test]
    fn a_track_above_is_pushed_up() {
        let p = pusher(
            P::new(2_000_000, -300_000),
            P::new(8_000_000, -300_000),
            200_000,
        );
        let got = track(
            &7u32,
            &[P::new(0, 0), P::new(10_000_000, 0)],
            200_000,
            &p,
            150_000,
        )
        .unwrap();
        assert!(got.iter().all(|q| q.y >= 0), "{got:?}");
        clear(&got, 200_000, &p, 150_000);
    }

    #[test]
    fn a_track_already_clear_is_unchanged() {
        let p = pusher(
            P::new(2_000_000, 3_000_000),
            P::new(8_000_000, 3_000_000),
            200_000,
        );
        let t = vec![P::new(0, 0), P::new(10_000_000, 0)];
        assert_eq!(track(&7u32, &t, 200_000, &p, 150_000).unwrap(), t);
    }

    #[test]
    fn a_crossing_has_no_side() {
        let p = pusher(
            P::new(5_000_000, -2_000_000),
            P::new(5_000_000, 2_000_000),
            200_000,
        );
        let r = track(
            &7u32,
            &[P::new(0, 0), P::new(10_000_000, 0)],
            200_000,
            &p,
            150_000,
        );
        assert_eq!(r, Err(Refusal::Crosses { by: 7 }));
    }

    #[test]
    fn a_pinned_end_too_near_is_blocked() {
        let p = pusher(
            P::new(-1_000_000, 100_000),
            P::new(3_000_000, 100_000),
            200_000,
        );
        let r = track(
            &7u32,
            &[P::new(0, 0), P::new(10_000_000, 0)],
            200_000,
            &p,
            150_000,
        );
        assert!(matches!(r, Err(Refusal::Blocked { by: 7 })), "{r:?}");
    }

    #[test]
    fn a_bent_pusher_is_gone_round_on_the_tracks_side() {
        // The new copper turns up at 45° above the track.
        let pts = [
            P::new(1_000_000, 300_000),
            P::new(5_000_000, 300_000),
            P::new(9_000_000, 4_300_000),
        ];
        let p = Pusher {
            net: 1,
            layer: 0,
            segs: vec![(pts[0], pts[1]), (pts[1], pts[2])],
            half: 100_000,
            body: crate::world::stroke_body(
                &crate::corner::edges(pts[0], &crate::corner::lines(&pts)),
                200_000,
            ),
            what: Placing::Track,
        };
        let got = track(
            &7u32,
            &[P::new(0, 0), P::new(10_000_000, 0)],
            200_000,
            &p,
            150_000,
        )
        .unwrap();
        assert!(got.iter().all(|q| q.y <= 0), "{got:?}");
        clear(&got, 200_000, &p, 150_000);
    }
}
