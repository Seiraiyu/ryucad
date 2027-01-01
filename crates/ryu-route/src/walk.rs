//! Walkaround (design 1036): a path that meets an obstacle goes round its
//! hull on the shorter side; two equally short sides are the caller's to
//! choose, never this crate's. Hulls of obstacles that meet are walked as
//! one. Work is bounded: a detour past its cap, or too many splices, is
//! refused.

use ryu_board::geom::{Contour, Edge, Nm, Point, Rect, Region, orient};
use ryu_board::model::Polarity;
use ryu_board::shape::Shape;
use ryu_copper::measure::{self, Body, BodyOptions, Verdict};

use crate::hull;
use crate::world::{Clearances, Item, Lesser, Obstacles, Placing};

/// A gap the walker couldn't use (ryueda 23.D, #1704): between `a` and
/// `b` it had `had_nm`; a track of `width_nm` needs `need_nm` from each.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gap<K> {
    pub a: K,
    pub b: K,
    pub had_nm: Nm,
    pub width_nm: Nm,
    pub need_nm: [Nm; 2],
}

impl<K> Gap<K> {
    /// The room a track needs between the two: its width and each side's
    /// clearance.
    pub fn needed_nm(&self) -> Nm {
        self.width_nm + self.need_nm[0] + self.need_nm[1]
    }
    /// How much more room it needs than it had.
    pub fn short_nm(&self) -> Nm {
        self.needed_nm() - self.had_nm
    }
}

/// One obstacle the route was closer to than it may be (ryueda 27.D,
/// #1999): the net refused, on `layer`, had `had_nm` to it and needs
/// `need_nm`, its track being `width_nm` wide.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Beside {
    pub net: u32,
    pub layer: usize,
    pub had_nm: Nm,
    pub need_nm: Nm,
    pub width_nm: Nm,
}

impl Beside {
    /// How much farther off it must be.
    pub fn short_nm(&self) -> Nm {
        self.need_nm - self.had_nm
    }

    /// The figure for copper drawn along `path` (one point for an end)
    /// beside `item`, which asks `need`; `None` where it has its room.
    pub fn of<K>(
        path: &[Point],
        layer: usize,
        net: u32,
        width: Nm,
        item: &Item<K>,
        need: Nm,
    ) -> Option<Beside> {
        let legs: Vec<[Point; 2]> = match path {
            [p] => vec![[*p, *p]],
            _ => path.windows(2).map(|s| [s[0], s[1]]).collect(),
        };
        let had = (legs.iter())
            .filter_map(|[a, b]| measure::distance(&Body::stroke(*a, *b, width), &item.body))
            .map(|d| d.nm)
            .min()?;
        (had < need).then_some(Beside {
            net,
            layer,
            had_nm: had,
            need_nm: need,
            width_nm: width,
        })
    }
}

/// Why a route can't be made legal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal<K> {
    /// Nothing legal goes round `by` (or the detour grew past its cap);
    /// `narrowest`: the gap closest to passing among what it walked round,
    /// when one was too narrow (ryueda 23.D); `beside`: how much nearer
    /// `by` than it may be the route was, where that one obstacle stopped
    /// it (ryueda 27.D).
    Blocked {
        by: K,
        narrowest: Option<Gap<K>>,
        beside: Option<Beside>,
    },
    /// Both sides of `by` are equally short: the caller gives a waypoint.
    Ambiguous { by: K, sides: [Vec<Point>; 2] },
    /// No via place within the search.
    NoRoom {
        nearest_blocked_by: Option<K>,
        searched_nm: Nm,
    },
    /// A shove reached `by` (fixed, or past a cap) through `chain`: the
    /// items pushed, from the first.
    Pushed { by: K, chain: Vec<K> },
    /// The new copper crosses `by`: no side to push it to.
    Crosses { by: K },
    /// A pair's pads are crossed at the far end (ryueda 8.C); `at` is
    /// where one half can change layer.
    Crossed { at: Point },
    /// The topology doesn't settle a pair's sides (its pads lie in line
    /// with its first or last leg, or a via is asked `near`).
    Unsettled { at: Point },
    /// A pair's inside half can't turn: a segment too short for the
    /// offset (`at`: the corner).
    NoTurn { at: Point },
    /// A pair asked to leave its pads straight has no room to at the pad
    /// at `at` (ryueda 27.D, #2001): the caller lays it without.
    NoExit { at: Point },
}

impl<K> Refusal<K> {
    /// Blocked by `by`, with no figure to give.
    pub fn blocked(by: K) -> Refusal<K> {
        Refusal::Blocked {
            by,
            narrowest: None,
            beside: None,
        }
    }
}

/// The most hulls one path may splice in.
pub const MAX_SPLICES: usize = 256;
/// The most items one hull may gather.
const MAX_MERGED: usize = 64;

pub(crate) fn seg_len(a: Point, b: Point) -> f64 {
    let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
    ryu_math::sqrt(dx * dx + dy * dy)
}

pub(crate) fn path_len(pts: &[Point]) -> f64 {
    pts.windows(2).map(|w| seg_len(w[0], w[1])).sum()
}

/// The other-net items `a→b` (width `w`) comes closer to than their need,
/// with that need; an uncertain verdict counts as a collision.
pub(crate) fn collisions<K: Clone>(
    a: Point,
    b: Point,
    layer: usize,
    net: u32,
    w: Nm,
    obstacles: &impl Obstacles<K>,
    clearances: &impl Clearances<K>,
) -> Vec<(Item<K>, Nm)> {
    let body = Body::stroke(a, b, w);
    obstacles
        .near(layer, &body, clearances.reach())
        .into_iter()
        .filter(|i| i.net != Some(net))
        .filter(|i| i.blocks.stops(Placing::Track))
        .filter_map(|i| {
            let need = clearances.need_placing(net, crate::world::Placing::Track, &i, layer);
            (measure::closer(&body, &i.body, need) != Verdict::No).then_some((i, need))
        })
        .collect()
}

/// Inside or on a counterclockwise convex ring.
fn inside(ring: &[Point], p: Point) -> bool {
    (0..ring.len()).all(|i| orient(ring[i], ring[(i + 1) % ring.len()], p) >= 0)
}

/// Where `a→b` crosses `c→d`: its parameter along `a→b` as a fraction
/// `(num, den)`, `den > 0`, and the point rounded away from `away`.
fn cross(a: Point, b: Point, c: Point, d: Point, away: Point) -> Option<((i128, i128), Point)> {
    let r = (b.x as i128 - a.x as i128, b.y as i128 - a.y as i128);
    let s = (d.x as i128 - c.x as i128, d.y as i128 - c.y as i128);
    let den = r.0 * s.1 - r.1 * s.0;
    if den == 0 {
        return None;
    }
    let q = (c.x as i128 - a.x as i128, c.y as i128 - a.y as i128);
    let (tn, un) = (q.0 * s.1 - q.1 * s.0, q.0 * r.1 - q.1 * r.0);
    let (tn, un, den) = if den < 0 {
        (-tn, -un, -den)
    } else {
        (tn, un, den)
    };
    if tn < 0 || tn > den || un < 0 || un > den {
        return None;
    }
    let fx = a.x as i128 * den + tn * r.0;
    let fy = a.y as i128 * den + tn * r.1;
    // Rounded away from `away` along each axis.
    let round = |f: i128, centre: i64| -> i64 {
        let (q, m) = (f.div_euclid(den), f.rem_euclid(den));
        if m == 0 || (centre as i128) * den > f {
            q as i64
        } else {
            q as i64 + 1
        }
    };
    Some(((tn, den), Point::new(round(fx, away.x), round(fy, away.y))))
}

/// A parameter along a segment, `num / den`, `den > 0`.
type Frac = (i128, i128);

fn before(x: Frac, y: Frac) -> bool {
    x.0 * y.1 < y.0 * x.1
}

/// The whole box as a body: what a hull may meet anywhere inside it (a
/// corner-to-corner probe misses obstacles near the other two corners).
pub fn box_body(r: Rect) -> Body {
    let c = [
        r.min,
        Point::new(r.max.x, r.min.y),
        r.max,
        Point::new(r.min.x, r.max.y),
    ];
    match Contour::new((0..4).map(|i| Edge::line(c[i], c[(i + 1) % 4])).collect()) {
        Ok(contour) => Body::of_shape(
            &Shape::regions(Polarity::Positive, [Region::solid(contour)]),
            &BodyOptions::default(),
        ),
        // A box of no area: its diagonal is all of it.
        Err(_) => Body::stroke(r.min, r.max, 0),
    }
}

/// How a walk may turn (ryueda 27.D, #2002): at 45° too, round octagons,
/// or at right angles alone, round boxes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turns {
    Eighths,
    Right,
}

impl Turns {
    /// How a route of `corners` turns.
    pub fn of(corners: crate::leg::Corners) -> Turns {
        match corners {
            crate::leg::Corners::Deg90 => Turns::Right,
            _ => Turns::Eighths,
        }
    }

    /// The ring round one body grown by `g`.
    pub(crate) fn round(self, body: &Body, g: Nm) -> Option<Vec<Point>> {
        match self {
            Turns::Eighths => hull::round(body, g),
            Turns::Right => Some(hull::square(body.bounds()?, g)),
        }
    }

    /// The ring round a box grown by `g`.
    fn boxed(self, r: Rect, g: Nm) -> Vec<Point> {
        match self {
            Turns::Eighths => hull::hull(r, g),
            Turns::Right => hull::square(r, g),
        }
    }

    /// The directions an end may leave a ring by: the axes, then 45°.
    fn ways(self) -> &'static [(i128, i128)] {
        const WAYS: [(i128, i128); 8] = [
            (1, 0),
            (0, 1),
            (-1, 0),
            (0, -1),
            (1, 1),
            (-1, 1),
            (-1, -1),
            (1, -1),
        ];
        match self {
            Turns::Eighths => &WAYS,
            Turns::Right => &WAYS[..4],
        }
    }
}

/// What a ring was gathered from: each item with its need.
type Members<K> = Vec<(Item<K>, Nm)>;

/// The hull round `items` (each grown by its need, half the width and a
/// nanometre), gathering every other item whose hull meets it, unless that
/// item's hull holds `a` or `b`.
#[allow(clippy::too_many_arguments)]
fn gathered<K: Clone + Ord>(
    first: (Item<K>, Nm),
    a: Point,
    b: Point,
    layer: usize,
    net: u32,
    w: Nm,
    obstacles: &impl Obstacles<K>,
    clearances: &impl Clearances<K>,
    turns: Turns,
) -> (Vec<Point>, K, Members<K>) {
    let grow = |need: Nm| need + w / 2 + w % 2 + 1;
    let by = first.0.key.clone();
    let mut keys = vec![first.0.key.clone()];
    let mut members = vec![first.clone()];
    let mut boxed: Rect = first.0.body.bounds().expect("an obstacle has a body");
    let mut g = grow(first.1);
    loop {
        // One obstacle by its own shape; several by the box round them.
        let ring = match &members[..] {
            [(only, _)] => turns.round(&only.body, g).expect("an obstacle has a body"),
            _ => turns.boxed(boxed, g),
        };
        let rb = ring_box(&ring);
        let probe = box_body(rb);
        let mut joined = false;
        for it in obstacles.near(layer, &probe, clearances.reach() + g) {
            if it.net == Some(net)
                || !it.blocks.stops(Placing::Track)
                || keys.contains(&it.key)
                || keys.len() >= MAX_MERGED
            {
                continue;
            }
            let Some(ib) = it.body.bounds() else { continue };
            let need = clearances.need_placing(net, crate::world::Placing::Track, &it, layer);
            let ig = grow(need);
            let ih = turns.round(&it.body, ig).expect("a body with a box");
            if inside(&ih, a) || inside(&ih, b) {
                continue;
            }
            let ihb = ring_box(&ih);
            let meets = ihb.min.x <= rb.max.x
                && ihb.max.x >= rb.min.x
                && ihb.min.y <= rb.max.y
                && ihb.max.y >= rb.min.y;
            if meets {
                keys.push(it.key.clone());
                members.push((it.clone(), need));
                boxed = hull::union(boxed, ib);
                g = g.max(ig);
                joined = true;
            }
        }
        if !joined {
            return (ring, by, members);
        }
    }
}

/// The gap closest to passing among `members` (ryueda 23.D): each pair
/// measured exactly, the smallest shortfall first, then the least room,
/// then the keys; a pair with room enough is no gap.
fn narrowest<K: Clone + Ord>(members: &[(Item<K>, Nm)], w: Nm) -> Option<Gap<K>> {
    let mut best: Option<Gap<K>> = None;
    for (i, (x, nx)) in members.iter().enumerate() {
        for (y, ny) in &members[i + 1..] {
            let Some(d) = measure::distance(&x.body, &y.body) else {
                continue;
            };
            let (a, b, need) = if x.key <= y.key {
                (x.key.clone(), y.key.clone(), [*nx, *ny])
            } else {
                (y.key.clone(), x.key.clone(), [*ny, *nx])
            };
            let g = Gap {
                a,
                b,
                had_nm: d.nm,
                width_nm: w,
                need_nm: need,
            };
            if g.had_nm >= g.needed_nm() {
                continue;
            }
            let better = best.as_ref().is_none_or(|e| {
                (g.short_nm(), g.had_nm, &g.a, &g.b) < (e.short_nm(), e.had_nm, &e.a, &e.b)
            });
            if better {
                best = Some(g);
            }
        }
    }
    best
}

/// The box round a ring.
fn ring_box(ring: &[Point]) -> Rect {
    let (mut lo, mut hi) = (ring[0], ring[0]);
    for p in ring {
        lo = Point::new(lo.x.min(p.x), lo.y.min(p.y));
        hi = Point::new(hi.x.max(p.x), hi.y.max(p.y));
    }
    Rect::new(lo, hi)
}

/// The two ways round `ring` (counterclockwise, simple) for `a→b`: from
/// where the segment first enters it to where it last leaves, along the
/// ring counterclockwise and then clockwise. `None` when the segment
/// doesn't cross two different edges.
pub(crate) fn detour(a: Point, b: Point, ring: &[Point]) -> Option<[Vec<Point>; 2]> {
    detour_from(a, b, ring, None, None)
}

/// A point on a ring and the edge it is on.
type OnRing = (Point, usize);

/// [`detour`] for an end inside the ring: `out` is where `a` reaches it,
/// `back` where `b` does ([`way_out`]).
fn detour_from(
    a: Point,
    b: Point,
    ring: &[Point],
    out: Option<OnRing>,
    back: Option<OnRing>,
) -> Option<[Vec<Point>; 2]> {
    let n = ring.len();
    let bx = ring_box(ring);
    let c = Point::new((bx.min.x + bx.max.x) / 2, (bx.min.y + bx.max.y) / 2);
    let mut xs: Vec<(Frac, Point, usize)> = (0..n)
        .filter_map(|i| cross(a, b, ring[i], ring[(i + 1) % n], c).map(|(t, p)| (t, p, i)))
        .collect();
    xs.sort_by(|x, y| (x.0.0 * y.0.1).cmp(&(y.0.0 * x.0.1)).then(x.2.cmp(&y.2)));
    let entry = match out {
        Some(at) => at,
        None => xs.first().map(|x| (x.1, x.2))?,
    };
    let exit = match back {
        Some(at) => at,
        None => xs.last().map(|x| (x.1, x.2))?,
    };
    // On one edge: only an end inside the ring may leave by the edge the
    // segment crosses, straight along it one way and all round the other.
    let ahead = (entry.1 == exit.1).then(|| {
        let e = ring[(entry.1 + 1) % n].minus(ring[entry.1]);
        let d = exit.0.minus(entry.0);
        e.0 * d.0 + e.1 * d.1 >= 0
    });
    if ahead.is_some() && out.is_none() && back.is_none() {
        return None;
    }
    // Counterclockwise: from the entry edge's far corner on to the exit
    // edge's near corner; clockwise the other way.
    let mut ccw = vec![entry.0];
    if ahead != Some(true) {
        let mut i = (entry.1 + 1) % n;
        loop {
            ccw.push(ring[i]);
            if i == exit.1 {
                break;
            }
            i = (i + 1) % n;
        }
    }
    ccw.push(exit.0);
    let mut cw = vec![entry.0];
    if ahead != Some(false) {
        let mut i = entry.1;
        loop {
            cw.push(ring[i]);
            if i == (exit.1 + 1) % n {
                break;
            }
            i = (i + n - 1) % n;
        }
    }
    cw.push(exit.0);
    Some([ccw, cw])
}

/// The way out of `ring` for a track's end `p` inside it that keeps every
/// member's need all the same (ryueda 27.D, #1999: the ring's corners
/// reach past what they stand round): the shortest leg along an axis or
/// at 45° that meets the ring at a nanometre point and clears them.
fn way_out<K>(
    ring: &[Point],
    p: Point,
    members: &[(Item<K>, Nm)],
    w: Nm,
    turns: Turns,
) -> Option<OnRing> {
    let clear = |q: Point| {
        let leg = Body::stroke(p, q, w);
        (members.iter()).all(|(it, need)| measure::closer(&leg, &it.body, *need) == Verdict::No)
    };
    if !clear(p) {
        return None;
    }
    let n = ring.len();
    let mut ways: Vec<(i128, usize, OnRing)> = Vec::new();
    for (turn, &s) in turns.ways().iter().enumerate() {
        for i in 0..n {
            let (c, d) = (ring[i], ring[(i + 1) % n]);
            let e = d.minus(c);
            // How far inside the edge `p` lies, and how fast `s` nears it.
            let deep = orient(c, d, p);
            let speed = e.1 * s.0 - e.0 * s.1;
            if speed <= 0 || deep % speed != 0 {
                continue;
            }
            let k = (deep / speed) as i64;
            let q = p.offset(s.0 as i64 * k, s.1 as i64 * k);
            let along = q.minus(c);
            let t = e.0 * along.0 + e.1 * along.1;
            if t < 0 || t > e.0 * e.0 + e.1 * e.1 {
                continue;
            }
            let k = i128::from(k);
            ways.push((k * k * (s.0 * s.0 + s.1 * s.1), turn, (q, i)));
        }
    }
    ways.sort_by_key(|x| (x.0, x.1, x.2.1));
    ways.into_iter().map(|x| x.2).find(|(q, _)| clear(*q))
}

/// `pts` with every segment's obstacles walked round, or why not. Where
/// both sides of one are as short, `sides` says which is taken, each in
/// turn (counterclockwise when true); past them it is ambiguous. `turns`
/// is how it may turn. Inside a ring, an end leaves by its [`way_out`]; a
/// bend of `pts` only at right angles, where every leg off an axis has
/// one. At 45° a bend with a way out let the walk thread a connector's
/// pins one by one and double back, where a search finds a clean way.
#[allow(clippy::too_many_arguments)]
pub fn walk<K: Clone + Ord>(
    pts: &[Point],
    layer: usize,
    net: u32,
    w: Nm,
    obstacles: &impl Obstacles<K>,
    clearances: &impl Clearances<K>,
    detour_max: Nm,
    sides: &mut dyn Iterator<Item = bool>,
    turns: Turns,
) -> Result<Vec<Point>, Refusal<K>> {
    let mut taken = Vec::new();
    let mut asked = std::iter::from_fn(|| {
        let side = sides.next()?;
        taken.push(side);
        Some(side)
    });
    let full = walk_by(
        pts, layer, net, w, obstacles, clearances, detour_max, &mut asked, turns,
    );
    // Nothing in the way, or refused for what no narrower ring mends.
    let again = match &full {
        Ok(path) => path != pts,
        Err(e) => matches!(e, Refusal::Blocked { .. }),
    };
    if !clearances.has_lesser() || !again {
        return full;
    }
    // Rings by the least needs are the narrowest, and a path round them may
    // still keep every need in full (ryueda 29): asked of each segment. It
    // is taken where none was found, or where it is the shorter. Only a
    // walk that found none asks for more sides than it took.
    let more = if full.is_ok() { 0 } else { usize::MAX };
    let mut asked = taken.into_iter().chain(sides.take(more));
    let lesser = Lesser(clearances);
    match walk_by(
        pts, layer, net, w, obstacles, &lesser, detour_max, &mut asked, turns,
    ) {
        Ok(path)
            if (full.as_ref()).map_or(true, |f| path_len(&path) < path_len(f))
                && (path.windows(2)).all(|s| {
                    collisions(s[0], s[1], layer, net, w, obstacles, clearances).is_empty()
                }) =>
        {
            Ok(path)
        }
        _ => full,
    }
}

/// [`walk`] by one set of needs.
#[allow(clippy::too_many_arguments)]
fn walk_by<K: Clone + Ord>(
    pts: &[Point],
    layer: usize,
    net: u32,
    w: Nm,
    obstacles: &impl Obstacles<K>,
    clearances: &impl Clearances<K>,
    detour_max: Nm,
    sides: &mut dyn Iterator<Item = bool>,
    turns: Turns,
) -> Result<Vec<Point>, Refusal<K>> {
    let mut out = vec![pts[0]];
    let mut todo: Vec<Point> = pts[1..].iter().rev().copied().collect();
    let mut splices = 0;
    let leaves = |ring: &[Point], p: Point, members: &[(Item<K>, Nm)]| {
        let end = p == pts[0] || p == pts[pts.len() - 1];
        if !end && !(turns == Turns::Right && pts.contains(&p)) {
            return None;
        }
        way_out(ring, p, members, w, turns)
    };
    while let Some(b) = todo.pop() {
        let a = *out.last().expect("a start");
        if a == b {
            continue;
        }
        let hits = collisions(a, b, layer, net, w, obstacles, clearances);
        if hits.is_empty() {
            out.push(b);
            continue;
        }
        // The first obstacle along the segment: least entry into its hull.
        let mut first: Option<(Frac, (Item<K>, Nm))> = None;
        for (it, need) in hits {
            let ring = (turns.round(&it.body, need + w / 2 + w % 2 + 1)).expect("a body");
            let lone = [(it, need)];
            for p in [a, b] {
                if inside(&ring, p) && leaves(&ring, p, &lone).is_none() {
                    let [(it, need)] = lone;
                    return Err(Refusal::Blocked {
                        beside: Beside::of(&[p], layer, net, w, &it, need),
                        by: it.key,
                        narrowest: None,
                    });
                }
            }
            let [(it, need)] = lone;
            let n = ring.len();
            let rb = ring_box(&ring);
            let c = Point::new((rb.min.x + rb.max.x) / 2, (rb.min.y + rb.max.y) / 2);
            let t = if inside(&ring, a) {
                (0, 1)
            } else {
                (0..n)
                    .filter_map(|i| cross(a, b, ring[i], ring[(i + 1) % n], c).map(|x| x.0))
                    .reduce(|x, y| if before(y, x) { y } else { x })
                    .unwrap_or((1, 1))
            };
            let better = match &first {
                None => true,
                Some((ft, (fi, _))) => {
                    before(t, *ft) || (t.0 * ft.1 == ft.0 * t.1 && it.key < fi.key)
                }
            };
            if better {
                first = Some((t, (it, need)));
            }
        }
        let (_, hit) = first.expect("a hit");
        let (ring, by, members) = gathered(hit, a, b, layer, net, w, obstacles, clearances, turns);
        // Each end inside the ring needs its way out of it.
        let mut ways = [None; 2];
        for (way, p) in ways.iter_mut().zip([a, b]) {
            if !inside(&ring, p) {
                continue;
            }
            *way = leaves(&ring, p, &members);
            if way.is_none() {
                return Err(Refusal::Blocked {
                    by,
                    narrowest: narrowest(&members, w),
                    beside: None,
                });
            }
        }
        let Some([ccw, cw]) = detour_from(a, b, &ring, ways[0], ways[1]) else {
            return Err(Refusal::Blocked {
                by,
                narrowest: narrowest(&members, w),
                beside: None,
            });
        };
        let (lc, lw) = (path_len(&ccw), path_len(&cw));
        let left = if (lc - lw).abs() < 1.0 {
            let Some(asked) = sides.next() else {
                return Err(Refusal::Ambiguous {
                    by,
                    sides: [ccw, cw],
                });
            };
            asked
        } else {
            lc < lw
        };
        let side = if left { ccw } else { cw };
        splices += 1;
        // The whole path as it would now be: what is done, the detour, and
        // what is still to go.
        let mut whole = out.clone();
        whole.extend(side.iter().copied());
        whole.push(b);
        whole.extend(todo.iter().rev().copied());
        let so_far = path_len(&whole);
        if splices > MAX_SPLICES || so_far > detour_max as f64 {
            return Err(Refusal::Blocked {
                by,
                narrowest: narrowest(&members, w),
                beside: None,
            });
        }
        todo.push(b);
        for p in side.into_iter().rev() {
            todo.push(p);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Flat, Pads, pad};
    use ryu_board::geom::Point as P;

    fn clear(pts: &[P], items: &[Item<u32>]) {
        for it in items {
            for s in pts.windows(2) {
                let b = Body::stroke(s[0], s[1], 200_000);
                assert_eq!(
                    measure::closer(&b, &it.body, 150_000),
                    Verdict::No,
                    "{s:?} {}",
                    it.key
                );
            }
        }
    }

    /// A pad of key 2 asks 1 mm, and 0.1 mm where a path is looked for
    /// again; any other 0.1 mm.
    struct Wide {
        again: bool,
    }

    impl Clearances<u32> for Wide {
        fn need(&self, _: u32, it: &Item<u32>, _: usize) -> i64 {
            if it.key == 2 { 1_000_000 } else { 100_000 }
        }
        fn lesser(&self, _: u32, _: Placing, _: &Item<u32>, _: usize) -> i64 {
            100_000
        }
        fn has_lesser(&self) -> bool {
            self.again
        }
        fn reach(&self) -> i64 {
            1_000_000
        }
    }

    /// ryueda 29: a pad with a wide need beside the one in the way makes
    /// one wide ring of both, too long a way round. The path round the one
    /// alone is taken where it keeps the other's need in full, and only
    /// there.
    #[test]
    fn a_blocked_walk_is_looked_for_again_and_held_to_the_full_need() {
        let go = |y: i64, again: bool, detour: i64| {
            let w = Pads(vec![pad(1, 5_000_000, 50_000), pad(2, 5_000_000, y)]);
            walk(
                &[Point::new(0, 0), Point::new(10_000_000, 0)],
                0,
                1,
                150_000,
                &w,
                &Wide { again },
                detour,
                &mut std::iter::empty(),
                Turns::Eighths,
            )
        };
        // Round the first pad below, 1.75 mm from the second.
        assert!(go(1_700_000, false, 11_200_000).is_err());
        let path = go(1_700_000, true, 11_200_000).unwrap();
        assert!(path.len() > 2 && path.iter().all(|p| p.y <= 0), "{path:?}");
        // The same path, 0.98 mm from the second.
        assert!(go(925_000, false, 11_200_000).is_err());
        assert!(go(925_000, true, 11_200_000).is_err());
        // With room for the one wide ring, the shorter path all the same,
        // and only where it keeps the full need.
        let wide = go(1_700_000, false, 50_000_000).unwrap();
        assert!(path_len(&path) < path_len(&wide), "{wide:?}");
        assert_eq!(go(1_700_000, true, 50_000_000).unwrap(), path);
        let wide = go(925_000, false, 50_000_000).unwrap();
        assert_eq!(go(925_000, true, 50_000_000).unwrap(), wide);
    }

    /// Review of 8.A: a hull meeting the first's box near a corner off its
    /// diagonal is gathered too (the probe is the whole box).
    #[test]
    fn hulls_meeting_off_the_diagonal_are_gathered() {
        let w = Pads(vec![
            pad(1, 5_000_000, 300_000),
            pad(2, 5_900_000, -450_000),
        ]);
        let (ring, _, _) = gathered(
            (w.0[0].clone(), 150_000),
            P::new(0, 0),
            P::new(10_000_000, 0),
            0,
            1,
            200_000,
            &w,
            &Flat(150_000),
            Turns::Eighths,
        );
        let rb = Rect::new(ring[0], ring[4]);
        let p2 = w.0[1].body.bounds().unwrap();
        assert!(
            rb.min.x <= p2.min.x
                && rb.max.x >= p2.max.x
                && rb.min.y <= p2.min.y
                && rb.max.y >= p2.max.y,
            "pad 2 {p2:?} outside the hull's box {rb:?}"
        );
    }

    #[test]
    fn a_detour_round_a_segments_hull_ends_where_the_segment_crosses_it() {
        let ring = crate::hull::segment(
            P::new(4_000_000, 200_000),
            P::new(6_000_000, 200_000),
            600_000,
        );
        let [ccw, cw] = detour(P::new(0, 0), P::new(10_000_000, 0), &ring).unwrap();
        for side in [&ccw, &cw] {
            assert_eq!(side.first(), ccw.first());
            assert_eq!(side.last(), ccw.last());
            assert!(
                side[1..side.len() - 1].iter().all(|p| ring.contains(p)),
                "{side:?}"
            );
        }
        // The hull's centre lies above y = 0: ccw passes below, cw above.
        assert!(ccw.iter().all(|p| p.y <= 0), "{ccw:?}");
        assert!(cw.iter().any(|p| p.y > 200_000), "{cw:?}");
        assert!(detour(P::new(0, 5_000_000), P::new(10_000_000, 5_000_000), &ring).is_none());
    }

    #[test]
    fn a_keepout_of_vias_alone_lets_a_track_through() {
        let mut k = pad(1, 5_000_000, 0);
        k.net = None;
        k.blocks = crate::world::Blocks::Vias;
        let w = Pads(vec![k]);
        let pts = walk(
            &[P::new(0, 0), P::new(10_000_000, 0)],
            0,
            1,
            200_000,
            &w,
            &Flat(0),
            i64::MAX,
            &mut std::iter::empty(),
            Turns::Eighths,
        )
        .unwrap();
        assert_eq!(pts.len(), 2, "{pts:?}");
    }

    #[test]
    fn a_leg_goes_round_a_pad_on_its_shorter_side_and_stays_clear() {
        let w = Pads(vec![pad(1, 5_000_000, 300_000)]);
        let pts = walk(
            &[P::new(0, 0), P::new(10_000_000, 0)],
            0,
            1,
            200_000,
            &w,
            &Flat(150_000),
            i64::MAX,
            &mut std::iter::empty(),
            Turns::Eighths,
        )
        .unwrap();
        assert!(pts.len() > 2, "{pts:?}");
        assert!(pts.iter().all(|p| p.y <= 0), "{pts:?}");
        assert_eq!(pts.last(), Some(&P::new(10_000_000, 0)));
        clear(&pts, &w.0);
    }

    #[test]
    fn a_pad_centred_on_the_leg_is_ambiguous() {
        let w = Pads(vec![pad(1, 5_000_000, 0)]);
        let r = walk(
            &[P::new(0, 0), P::new(10_000_000, 0)],
            0,
            1,
            200_000,
            &w,
            &Flat(150_000),
            i64::MAX,
            &mut std::iter::empty(),
            Turns::Eighths,
        );
        assert!(matches!(r, Err(Refusal::Ambiguous { by: 1, .. })), "{r:?}");
    }

    #[test]
    fn an_end_inside_a_pads_clearance_is_blocked() {
        let w = Pads(vec![pad(1, 0, 0)]);
        let r = walk(
            &[P::new(0, 0), P::new(10_000_000, 0)],
            0,
            1,
            200_000,
            &w,
            &Flat(150_000),
            i64::MAX,
            &mut std::iter::empty(),
            Turns::Eighths,
        );
        assert!(matches!(r, Err(Refusal::Blocked { by: 1, .. })), "{r:?}");
    }

    #[test]
    fn two_touching_hulls_are_walked_as_one() {
        let w = Pads(vec![pad(1, 4_500_000, 200_000), pad(2, 5_700_000, 200_000)]);
        let pts = walk(
            &[P::new(0, 0), P::new(10_000_000, 0)],
            0,
            1,
            200_000,
            &w,
            &Flat(150_000),
            i64::MAX,
            &mut std::iter::empty(),
            Turns::Eighths,
        )
        .unwrap();
        clear(&pts, &w.0);
    }

    #[test]
    fn own_net_copper_is_no_obstacle() {
        let mut p = pad(1, 5_000_000, 0);
        p.net = Some(1);
        let w = Pads(vec![p]);
        let pts = walk(
            &[P::new(0, 0), P::new(10_000_000, 0)],
            0,
            1,
            200_000,
            &w,
            &Flat(150_000),
            i64::MAX,
            &mut std::iter::empty(),
            Turns::Eighths,
        )
        .unwrap();
        assert_eq!(pts.len(), 2);
    }

    #[test]
    fn a_detour_past_its_cap_is_blocked() {
        let w = Pads(vec![pad(1, 5_000_000, 300_000)]);
        let r = walk(
            &[P::new(0, 0), P::new(10_000_000, 0)],
            0,
            1,
            200_000,
            &w,
            &Flat(150_000),
            10_000_000,
            &mut std::iter::empty(),
            Turns::Eighths,
        );
        assert!(matches!(r, Err(Refusal::Blocked { by: 1, .. })), "{r:?}");
    }

    #[test]
    fn a_gap_too_narrow_says_by_how_much() {
        // Two pads 0.4 mm apart (edges at y = ±200 µm), a 0.2 mm track with
        // 0.15 mm clearance each side: it needs 0.5 mm. The way round is past
        // the cap, so the walker refuses and says the gap it couldn't use.
        let w = Pads(vec![
            pad(1, 5_000_000, 450_000),
            pad(2, 5_000_000, -450_000),
        ]);
        let r = walk(
            &[P::new(0, 50_000), P::new(10_000_000, 50_000)],
            0,
            1,
            200_000,
            &w,
            &Flat(150_000),
            10_100_000,
            &mut std::iter::empty(),
            Turns::Eighths,
        );
        let Err(Refusal::Blocked {
            narrowest: Some(g), ..
        }) = r
        else {
            panic!("{r:?}")
        };
        assert_eq!((g.a, g.b), (1, 2), "{g:?}");
        assert_eq!(g.had_nm, 400_000, "{g:?}");
        assert_eq!(
            (g.width_nm, g.need_nm),
            (200_000, [150_000, 150_000]),
            "{g:?}"
        );
        assert_eq!(g.needed_nm(), 500_000);
        assert_eq!(g.short_nm(), 100_000);
    }

    #[test]
    fn hulls_merged_with_room_between_them_are_no_gap() {
        // 2 mm apart: room enough, but past the cap all the same.
        let w = Pads(vec![
            pad(1, 5_000_000, 1_250_000),
            pad(2, 5_000_000, -1_250_000),
        ]);
        let r = walk(
            &[P::new(0, 50_000), P::new(10_000_000, 50_000)],
            0,
            1,
            200_000,
            &w,
            &Flat(150_000),
            10_100_000,
            &mut std::iter::empty(),
            Turns::Eighths,
        );
        assert!(
            matches!(
                r,
                Err(Refusal::Blocked {
                    narrowest: None,
                    ..
                }) | Ok(_)
            ),
            "{r:?}"
        );
    }
}
