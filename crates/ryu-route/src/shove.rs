//! Push and shove (design 1036, ryueda 8.B): movable copper that new
//! copper comes too near is pushed aside on the side it already lies on.
//! A track goes round the new copper's hull, its ends kept; a via moves
//! the least, its tracks following; whatever moved is placed in turn,
//! through a queue ordered by step and key, within caps. Every push is
//! checked exactly; the caller's DRC judges the result again.

use std::collections::BTreeSet;

use ryu_board::geom::{Nm, Point, orient};
use ryu_copper::measure::{self, Body, Verdict};
use ryu_copper::poly::{self, FillRule, Rings};

use crate::hull;
use crate::leg::{Corners, Posture, leg, nearest_on};
use crate::trial::Trial;
use crate::walk::{MAX_SPLICES, Refusal, detour};
use crate::world::{Clearances, Item, Movable, Obstacles, Placing};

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
        return Err(Refusal::blocked(key.clone()));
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
        return Err(Refusal::blocked(key.clone()));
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
            return Err(Refusal::blocked(key.clone()));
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
            return Err(Refusal::blocked(key.clone()));
        }
        todo.push(b);
        for q in side.into_iter().rev() {
            todo.push(q);
        }
    }
    Ok(out)
}

/// A via's centre `at` (disc `d`) moved the least off `p`: along the line
/// from the nearest point of `p`'s segments through `at`, to where its
/// disc keeps `need` from `p`, checked exactly; `at` itself when clear.
pub fn via<K: Clone>(key: &K, at: Point, d: Nm, p: &Pusher, need: Nm) -> Result<Point, Refusal<K>> {
    let disc = |c: Point| Body::stroke(c, c, d);
    if measure::closer(&disc(at), &p.body, need) == Verdict::No {
        return Ok(at);
    }
    let q = p
        .segs
        .iter()
        .map(|&(a, b)| nearest_on(a, b, at))
        .min_by_key(|q| {
            let (dx, dy) = ((q.x - at.x) as i128, (q.y - at.y) as i128);
            (dx * dx + dy * dy, q.x, q.y)
        })
        .expect("a pusher has a segment");
    if q == at {
        return Err(Refusal::Crosses { by: key.clone() });
    }
    let want = (need + p.half + d / 2 + d % 2 + 1) as f64;
    let (dx, dy) = ((at.x - q.x) as f64, (at.y - q.y) as f64);
    let l = ryu_math::sqrt(dx * dx + dy * dy);
    // Rounded away from `q` on each axis.
    let away = |v: f64| {
        if v >= 0.0 {
            v.ceil() as i64
        } else {
            v.floor() as i64
        }
    };
    let step = (dx.signum() as i64, dy.signum() as i64);
    let mut c = Point::new(q.x + away(dx * want / l), q.y + away(dy * want / l));
    for _ in 0..4 {
        if measure::closer(&disc(c), &p.body, need) == Verdict::No {
            return Ok(c);
        }
        c = Point::new(c.x + step.0, c.y + step.1);
    }
    Err(Refusal::blocked(key.clone()))
}

/// A track with an end at `from` following its via to `to`: that end
/// moved, and its last leg built again (an axis segment and a 45° one).
pub fn follow(pts: &[Point], from: Point, to: Point) -> Vec<Point> {
    if pts.first() != Some(&from) {
        if pts.last() != Some(&from) {
            return pts.to_vec();
        }
        let rev: Vec<Point> = pts.iter().rev().copied().collect();
        return follow(&rev, from, to).into_iter().rev().collect();
    }
    let Some(&next) = pts.get(1) else {
        return vec![to];
    };
    let mut out = leg(to, next, Posture::Straight, Corners::Deg45);
    out.extend(pts[2..].iter().copied());
    out.dedup();
    out
}

/// How much one shove may do (design 1036's `shove_max_items` and
/// `shove_max_steps`; constants in 8.B).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caps {
    pub items: usize,
    pub steps: usize,
}

impl Caps {
    pub const DEFAULT: Caps = Caps {
        items: 64,
        steps: 1024,
    };
}

/// What an object pushes with where it is: one pusher per layer.
pub fn pushers_of<K>(m: &Movable<K>) -> Vec<Pusher> {
    match m {
        Movable::Track {
            net,
            layer,
            pts,
            width,
            ..
        } => vec![Pusher {
            net: *net,
            layer: *layer,
            segs: pts.windows(2).map(|s| (s[0], s[1])).collect(),
            half: (width + 1) / 2,
            body: m.body(*layer).expect("a track is on its layer"),
            what: Placing::Track,
        }],
        Movable::Via {
            net,
            at,
            drill,
            span,
            ..
        } => (span.0..=span.1)
            .filter_map(|l| {
                // Its copper there, none where it was left out, and its
                // size there (ryueda 22.B).
                let body = m.body(l)?;
                let d = m.diameter_on(l)?;
                Some(Pusher {
                    net: *net,
                    layer: l,
                    segs: vec![(*at, *at)],
                    half: (d + 1) / 2,
                    body,
                    // Rounded down, so its drill never comes too near.
                    what: Placing::Via {
                        ring: Some((d - drill) / 2),
                    },
                })
            })
            .collect(),
    }
}

/// Moves `was` to `now` in the trial, with the tracks a via takes along;
/// gives every object that moved, as it is now.
pub fn move_with<K: Clone + Ord, O: Obstacles<K>>(
    trial: &mut Trial<'_, K, O>,
    was: &Movable<K>,
    now: Movable<K>,
) -> Vec<Movable<K>> {
    let mut group = vec![(was.clone(), now.clone())];
    if let (
        Movable::Via {
            net,
            at: from,
            span,
            ..
        },
        Movable::Via { at: to, .. },
    ) = (was, &now)
    {
        for t in trial.attached(*net, *from, *span) {
            if let Movable::Track { pts, .. } = &t {
                let mut f = t.clone();
                if let Movable::Track { pts: fp, .. } = &mut f {
                    *fp = follow(pts, *from, *to);
                }
                group.push((t, f));
            }
        }
    }
    let mut out = Vec::new();
    for (w, n) in group {
        trial.moveto(&w, n.clone());
        out.push(n);
    }
    out
}

/// A queued push: its step, the object, the pusher, the need between them.
/// Last, the disc of a via that is too near, its drill's or its copper's
/// ([`disc_of`]): what the need is measured to. 0 for a track.
type Job<K> = (usize, K, usize, Nm, Nm);

/// The diameter of a via's item: its copper or its drill, both discs.
fn disc_of<K>(m: &Movable<K>, it: &Item<K>) -> Nm {
    match m {
        Movable::Track { .. } => 0,
        Movable::Via { diameter, .. } => {
            (it.body.bounds()).map_or(*diameter, |b| b.max.x - b.min.x)
        }
    }
}

fn with_chain<K>(r: Refusal<K>, chain: Vec<K>) -> Refusal<K> {
    match r {
        Refusal::Blocked { by, .. } => Refusal::Pushed { by, chain },
        other => other,
    }
}

/// Whether a via track `m` ends on is queued to be pushed.
fn end_waits<K: Clone + Ord, O: Obstacles<K>>(
    m: &Movable<K>,
    trial: &Trial<'_, K, O>,
    queue: &BTreeSet<Job<K>>,
) -> bool {
    let ends = m.ends();
    queue.iter().any(|(_, k, _, _, disc)| {
        *disc > 0
            && (trial.movable(k))
                .is_some_and(|v| v.net() == m.net() && v.ends().iter().any(|e| ends.contains(e)))
    })
}

/// Queues every movable item pusher `i` comes too near; a fixed one
/// refuses. One of `group` is passed over: it stays where it was put, and
/// `shove` pushes the item on from what was placed.
#[allow(clippy::too_many_arguments)]
fn queue_hits<K: Clone + Ord, O: Obstacles<K>>(
    i: usize,
    step: usize,
    group: &BTreeSet<K>,
    pushers: &[Pusher],
    chains: &[Vec<K>],
    trial: &Trial<'_, K, O>,
    clearances: &impl Clearances<K>,
    queue: &mut BTreeSet<Job<K>>,
) -> Result<(), Refusal<K>> {
    let p = &pushers[i];
    for it in trial.near(p.layer, &p.body, clearances.reach()) {
        if it.net == Some(p.net) || !it.blocks.stops(p.what) {
            continue;
        }
        let need = clearances.need_placing(p.net, p.what, &it, p.layer);
        if measure::closer(&p.body, &it.body, need) == Verdict::No {
            continue;
        }
        let blocked = || {
            if chains[i].is_empty() {
                Refusal::blocked(it.key.clone())
            } else {
                Refusal::Pushed {
                    by: it.key.clone(),
                    chain: chains[i].clone(),
                }
            }
        };
        if it.fixed {
            return Err(blocked());
        }
        let Some(m) = trial.movable(&it.key) else {
            return Err(blocked());
        };
        // By the object: a via's copper and its drill are two items of it.
        if group.contains(m.key()) {
            continue;
        }
        queue.insert((step, m.key().clone(), i, need, disc_of(&m, &it)));
    }
    Ok(())
}

/// Pushes every movable item `placed` comes too near out of its way, and
/// whatever those then come too near, in order of step and key, within
/// `caps`. The moves are left in `trial`; a refusal leaves the caller's
/// world as it was (drop the trial).
///
/// What the trial moved before (a via move's or a drag's own copper, which
/// `placed` pushes from) stays where it was put: what it pushed goes on
/// until it is clear of all of it, or refuses.
pub fn shove<K: Clone + Ord, O: Obstacles<K>>(
    placed: Vec<Pusher>,
    trial: &mut Trial<'_, K, O>,
    clearances: &impl Clearances<K>,
    caps: Caps,
) -> Result<(), Refusal<K>> {
    let group = trial.moved_keys();
    let n_placed = placed.len();
    let mut pushers = placed;
    let mut chains: Vec<Vec<K>> = vec![Vec::new(); n_placed];
    let mut queue: BTreeSet<Job<K>> = BTreeSet::new();
    for i in 0..n_placed {
        queue_hits(
            i, 0, &group, &pushers, &chains, trial, clearances, &mut queue,
        )?;
    }
    let mut steps = 0;
    while let Some((step, key, i, need, disc)) = queue.pop_first() {
        steps += 1;
        let base = chains[i].clone();
        let chain = |k: &K| {
            let mut c = base.clone();
            c.push(k.clone());
            c
        };
        if steps > caps.steps {
            return Err(Refusal::Pushed {
                by: key.clone(),
                chain: chain(&key),
            });
        }
        let Some(m) = trial.movable(&key) else {
            continue;
        };
        let p = pushers[i].clone();
        let now = match &m {
            Movable::Track {
                pts, width, layer, ..
            } => {
                if *layer != p.layer {
                    continue;
                }
                let moved = match track(&key, pts, *width, &p, need) {
                    Ok(moved) => moved,
                    // An end of it is on a via still to be pushed: that one
                    // first, and the track follows it (ryueda 29).
                    Err(_) if end_waits(&m, trial, &queue) => {
                        queue.insert((step + 1, key, i, need, disc));
                        continue;
                    }
                    Err(e) => return Err(with_chain(e, chain(&key))),
                };
                if moved == *pts {
                    continue;
                }
                let mut n = m.clone();
                if let Movable::Track { pts, .. } = &mut n {
                    *pts = moved;
                }
                n
            }
            Movable::Via { at, .. } => {
                let c = via(&key, *at, disc, &p, need).map_err(|e| with_chain(e, chain(&key)))?;
                if c == *at {
                    continue;
                }
                let mut n = m.clone();
                if let Movable::Via { at, .. } = &mut n {
                    *at = c;
                }
                n
            }
        };
        for now in move_with(trial, &m, now) {
            let k = now.key().clone();
            if trial.moved_count() > caps.items {
                return Err(Refusal::Pushed {
                    by: k.clone(),
                    chain: chain(&k),
                });
            }
            for np in pushers_of(&now) {
                pushers.push(np);
                chains.push(chain(&k));
                queue_hits(
                    pushers.len() - 1,
                    step + 1,
                    &group,
                    &pushers,
                    &chains,
                    trial,
                    clearances,
                    &mut queue,
                )?;
            }
            // Still too near what was placed: pushed by it again. Each of
            // its items, as a via's drill is on layers it has no copper on.
            for it in trial.items_of(&now) {
                for (pi, pl) in pushers[..n_placed].iter().enumerate() {
                    if pl.layer != it.layer || it.net == Some(pl.net) || !it.blocks.stops(pl.what) {
                        continue;
                    }
                    let need = clearances.need_placing(pl.net, pl.what, &it, pl.layer);
                    if measure::closer(&pl.body, &it.body, need) != Verdict::No {
                        queue.insert((step + 1, k.clone(), pi, need, disc_of(&now, &it)));
                    }
                }
            }
        }
    }
    Ok(())
}

/// The first item `placed` comes too near, refused: drags and via moves
/// in `walkaround` and `strict` modes, which push nothing.
pub fn clear<K: Clone + Ord, O: Obstacles<K>>(
    placed: &[Pusher],
    trial: &Trial<'_, K, O>,
    clearances: &impl Clearances<K>,
) -> Result<(), Refusal<K>> {
    for p in placed {
        if let Some(it) = trial
            .near(p.layer, &p.body, clearances.reach())
            .into_iter()
            .filter(|it| it.net != Some(p.net) && it.blocks.stops(p.what))
            .find(|it| {
                measure::closer(
                    &p.body,
                    &it.body,
                    clearances.need_placing(p.net, p.what, it, p.layer),
                ) != Verdict::No
            })
        {
            return Err(Refusal::blocked(it.key));
        }
    }
    Ok(())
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

    use crate::testing::{Flat, Tracks, flat_track};

    fn new_copper(y: i64) -> Vec<Pusher> {
        vec![pusher(P::new(2_000_000, y), P::new(8_000_000, y), 200_000)]
    }

    #[test]
    fn three_tracks_are_pushed_down_in_turn() {
        // New copper of net 1 at y = 0 (0.2 mm wide, 0.15 mm clearance:
        // 0.35 mm between centrelines); tracks of nets 2, 3, 4 below,
        // 0.351 mm apart, the first 0.34 mm away: each push brings the
        // next too near.
        let w = Tracks(
            vec![
                flat_track(1, 2, -340_000),
                flat_track(2, 3, -691_000),
                flat_track(3, 4, -1_042_000),
            ],
            vec![],
        );
        let mut t = Trial::new(&w);
        shove(new_copper(0), &mut t, &Flat(150_000), Caps::DEFAULT).unwrap();
        let moved = t.moved();
        assert_eq!(
            moved.iter().map(|(w, _)| *w.key()).collect::<Vec<_>>(),
            [1, 2, 3],
            "a three-deep cascade"
        );
        for (_, now) in &moved {
            let Movable::Track { pts, .. } = now else {
                unreachable!()
            };
            assert_eq!(
                (pts[0].x, pts.last().unwrap().x),
                (0, 10_000_000),
                "ends kept"
            );
        }
    }

    #[test]
    fn a_fixed_pad_in_the_way_refuses_with_the_chain() {
        let mut pad = crate::testing::pad(9, 5_000_000, -800_000);
        pad.net = Some(8);
        let w = Tracks(vec![flat_track(1, 2, -340_000)], vec![pad]);
        let mut t = Trial::new(&w);
        let r = shove(new_copper(0), &mut t, &Flat(150_000), Caps::DEFAULT);
        assert_eq!(
            r,
            Err(Refusal::Pushed {
                by: 9,
                chain: vec![1]
            })
        );
    }

    #[test]
    fn the_item_cap_refuses() {
        let w = Tracks(
            (0..5)
                .map(|k| flat_track(k + 1, k + 2, -340_000 - 351_000 * k as i64))
                .collect(),
            vec![],
        );
        let mut t = Trial::new(&w);
        let r = shove(
            new_copper(0),
            &mut t,
            &Flat(150_000),
            Caps {
                items: 2,
                steps: 1024,
            },
        );
        assert!(matches!(r, Err(Refusal::Pushed { .. })), "{r:?}");
    }

    #[test]
    fn the_same_world_shoves_alike_on_one_thread_and_eight() {
        let run = |n| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(n)
                .build()
                .unwrap()
                .install(|| {
                    let w = Tracks(
                        vec![flat_track(1, 2, -340_000), flat_track(2, 3, -691_000)],
                        vec![],
                    );
                    let mut t = Trial::new(&w);
                    shove(new_copper(0), &mut t, &Flat(150_000), Caps::DEFAULT).unwrap();
                    format!("{:?}", t.moved())
                })
        };
        assert_eq!(run(1), run(8));
    }

    #[test]
    fn a_via_moves_the_least_straight_away_from_the_new_copper() {
        let p = pusher(P::new(0, 0), P::new(10_000_000, 0), 200_000);
        let c = via(&3u32, P::new(5_000_000, 200_000), 600_000, &p, 150_000).unwrap();
        assert_eq!(c.x, 5_000_000);
        assert!(c.y > 200_000);
        assert_eq!(
            measure::closer(&Body::stroke(c, c, 600_000), &p.body, 150_000),
            Verdict::No
        );
        // Within a few nanometres of the least: 100 000 + 150 000 + 300 000.
        assert!(c.y - 550_000 <= 4, "{c:?}");
        assert_eq!(
            via(&3u32, P::new(5_000_000, 0), 600_000, &p, 150_000),
            Err(Refusal::Crosses { by: 3 })
        );
    }

    /// A track whose end is too near, on a via that is too near as well:
    /// the via is pushed and the track follows, whichever key comes first.
    #[test]
    fn a_track_held_by_a_via_to_be_pushed_follows_it() {
        for (track, held_by) in [(2, 3), (3, 2)] {
            let end = P::new(0, 500_000);
            let w = crate::testing::Joined(vec![
                Movable::Track {
                    key: track,
                    net: 2,
                    layer: 0,
                    pts: vec![end, P::new(5_000_000, 500_000)],
                    width: 200_000,
                    radius: 0,
                },
                Movable::Via {
                    key: held_by,
                    net: 2,
                    at: end,
                    diameter: 600_000,
                    drill: 300_000,
                    span: (0, 1),
                    diameters: vec![],
                },
            ]);
            let new = pusher(P::new(0, 0), P::new(0, 0), 600_000);
            let mut t = Trial::new(&w);
            shove(vec![new.clone()], &mut t, &Flat(150_000), Caps::DEFAULT).unwrap();
            assert_eq!(t.moved_count(), 2, "track {track}");
            let via = t.movable(&held_by).unwrap().ends()[0];
            assert!((750_000..=750_004).contains(&via.y), "{via:?}");
            assert!(t.movable(&track).unwrap().ends().contains(&via));
            let (probe, need) = (Body::stroke(P::new(0, 0), P::new(0, 0), 600_000), 150_000);
            for it in t.near(0, &probe, need) {
                assert_eq!(measure::closer(&new.body, &it.body, need), Verdict::No);
            }
        }
    }

    /// `Tracks` whose items have keys of their own, as a board's do: a via's
    /// copper on each layer isn't the key of the via.
    struct Keyed(Tracks);

    impl Obstacles<u32> for Keyed {
        fn near(&self, layer: usize, b: &Body, d: Nm) -> Vec<Item<u32>> {
            let mut out: Vec<Item<u32>> = self.0.0.iter().flat_map(|m| self.items_of(m)).collect();
            out.extend(self.0.1.iter().cloned());
            out.retain(|i| i.layer == layer && measure::within(b, &i.body, d) != Verdict::No);
            out
        }
        fn movable(&self, key: &u32) -> Option<Movable<u32>> {
            self.0.movable(&(key % 100))
        }
        fn items_of(&self, m: &Movable<u32>) -> Vec<Item<u32>> {
            let mut items = self.0.items_of(m);
            for it in &mut items {
                it.key += 100 * (it.layer as u32 + 1);
            }
            items
        }
    }

    /// A via put at (0, 0) with its 1 mm track, and another net's via near
    /// both. Pushed from either, it is still too near the other: the
    /// track's ends can't move, and the placed via could be pushed away
    /// from where it was asked for.
    #[test]
    fn what_was_placed_is_never_pushed_by_what_it_pushed() {
        let at = |x0: i64| {
            let via = Movable::Via {
                key: 2,
                net: 2,
                at: P::new(x0, 0),
                diameter: 600_000,
                drill: 300_000,
                span: (0, 1),
                diameters: vec![],
            };
            let track = Movable::Track {
                key: 1,
                net: 2,
                layer: 0,
                pts: vec![P::new(x0, 0), P::new(x0 + 1_000_000, 0)],
                width: 200_000,
                radius: 0,
            };
            [via, track]
        };
        let (was, now) = (at(-20_000_000), at(0));
        let go = |x: i64, y: i64, track_first: bool, locked: Vec<Item<u32>>| {
            let other = Movable::Via {
                key: 3,
                net: 3,
                at: P::new(x, y),
                diameter: 600_000,
                drill: 300_000,
                span: (0, 1),
                diameters: vec![],
            };
            let w = Keyed(Tracks([&was[..], &[other]].concat(), locked));
            let mut t = Trial::new(&w);
            for (was, now) in was.iter().zip(&now) {
                t.moveto(was, now.clone());
            }
            let mut placed: Vec<Pusher> = now.iter().flat_map(pushers_of).collect();
            if track_first {
                placed.reverse();
            }
            shove(placed.clone(), &mut t, &Flat(150_000), Caps::DEFAULT)?;
            for m in &now {
                assert_eq!(t.movable(m.key()).as_ref(), Some(m));
            }
            super::clear(&placed, &t, &Flat(150_000))?;
            Ok::<_, Refusal<u32>>(t.movable(&3).unwrap().ends()[0])
        };
        // From the via, then the track.
        let c = go(500_000, 300_000, false, vec![]).unwrap();
        assert!((550_000..=550_004).contains(&c.y), "{c:?}");
        // From the track, then the via.
        let c = go(100_000, 300_000, true, vec![]).unwrap();
        assert!(c.y > 730_000, "{c:?}");
        // A locked pad where it goes still refuses.
        let pad = crate::testing::pad(9, 700_000, 1_100_000);
        let r = go(500_000, 300_000, false, vec![pad]);
        assert!(
            matches!(&r, Err(Refusal::Pushed { by: 9, chain }) if *chain == [3]),
            "{r:?}"
        );
    }

    #[test]
    fn a_stacked_via_pushes_with_its_size_on_each_layer() {
        // 0.4 mm nominal, 0.8 mm on its inner layer (ryueda 22.B).
        let m: Movable<u32> = Movable::Via {
            key: 1,
            net: 1,
            at: P::new(0, 0),
            diameter: 400_000,
            drill: 200_000,
            span: (0, 1),
            diameters: vec![400_000, 800_000],
        };
        let ps = pushers_of(&m);
        assert_eq!(
            ps.iter().map(|p| (p.layer, p.half)).collect::<Vec<_>>(),
            [(0, 200_000), (1, 400_000)]
        );
        // A 0.6 mm via of another net beside it on the inner layer moves
        // clear of the larger disc: 400 000 + 150 000 + 300 000 away.
        let c = via(&3u32, P::new(0, 600_000), 600_000, &ps[1], 150_000).unwrap();
        assert_eq!(c.x, 0);
        assert!((850_000..=850_004).contains(&c.y), "{c:?}");
        assert_eq!(
            measure::closer(&Body::stroke(c, c, 600_000), &ps[1].body, 150_000),
            Verdict::No
        );
    }

    #[test]
    fn a_track_follows_its_via_with_its_last_leg_built_again() {
        let pts = [P::new(0, 0), P::new(4_000_000, 0), P::new(6_000_000, 0)];
        let got = follow(&pts, P::new(6_000_000, 0), P::new(6_000_000, 1_000_000));
        assert_eq!(got.first(), Some(&P::new(0, 0)));
        assert_eq!(got.last(), Some(&P::new(6_000_000, 1_000_000)));
        assert!(
            got.windows(2).all(|s| crate::leg::octilinear(s[0], s[1])),
            "{got:?}"
        );
        let rev: Vec<P> = got.iter().rev().copied().collect();
        let back = follow(&rev, P::new(6_000_000, 1_000_000), P::new(6_000_000, 0));
        assert_eq!(back.first(), Some(&P::new(6_000_000, 0)));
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
        assert!(matches!(r, Err(Refusal::Blocked { by: 7, .. })), "{r:?}");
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
