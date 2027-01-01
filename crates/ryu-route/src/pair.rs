//! Differential pairs (design 1036, ryueda 8.C): the pair routed as one
//! item. Its centreline runs from the midpoint of the two start pads,
//! through the caller's steps, to the midpoint of the two end pads, built
//! as a route's legs are and walked round obstacles as one track of the
//! pair's whole width (both nets' copper out of the obstacles, each
//! obstacle's need the larger of the two nets'). It is then offset into
//! two halves, mitred so the gap holds on every straight, or on
//! concentric arcs; the gap is checked exactly. A via step places two
//! vias across the centreline. Each pad runs to its half by a fan-out
//! leg: that is the uncoupled length. Which half takes which side is
//! geometric: the half whose start pad lies left of the first leg takes
//! the left. In shove mode both halves push as one placed set.

use ryu_board::geom::{Nm, Point, orient};
use ryu_copper::measure::{self, Body, Verdict};

use crate::leg::{Corners, Posture, leg};
use crate::route::{FixedOnly, Mode, Run, Step, edges_clear};
use crate::shove::{Caps, Pusher};
use crate::walk::{Refusal, Turns, seg_len, walk};
use crate::world::{Clearances, Item, Movable, Obstacles, Placing, stroke_body};

#[derive(Clone, Debug)]
pub struct PairAsk {
    /// The two nets, in the caller's order (P, then N).
    pub nets: [u32; 2],
    /// Each half's pad at the start and at the end, in `nets`' order.
    pub from: [Point; 2],
    pub to: [Point; 2],
    /// How the two pads are left at the start, and at the end; `None`
    /// lets each fan-out leg leave its pad as it will.
    pub leave: Option<Exit>,
    pub arrive: Option<Exit>,
    pub layer: usize,
    /// Waypoints and vias on the centreline (a via `near` is refused:
    /// two vias are placed, not one).
    pub steps: Vec<Step>,
    pub corners: Corners,
    pub posture: Posture,
    /// The centreline's corner radius; each half's is this less or more
    /// its offset, so their arcs are concentric.
    pub radius: Nm,
    /// Each half's width and the gap, per copper layer.
    pub width: Vec<Nm>,
    pub gap: Vec<Nm>,
    pub via_diameter: Nm,
    /// The two vias' centres apart.
    pub via_pitch: Nm,
    pub detour_factor: i64,
    pub mode: Mode,
    pub caps: Caps,
}

/// A straight way out of both pads at one end (#1925): each half runs
/// along `dir` for at least its `reach` from the pad's centre before it
/// first bends, and the pair comes together beyond the farther of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Exit {
    /// Out of the pads: one of the eight directions, each part -1, 0 or 1.
    pub dir: (i64, i64),
    /// Each half's run along `dir` from its pad's centre, in `nets`'
    /// order, nanometres.
    pub reach: [Nm; 2],
}

/// More than the nanometres rounding and the gap's growth may take from a
/// straight run.
const SLACK: Nm = 16;

impl Exit {
    /// `p` moved `k` steps of `dir`.
    fn at(&self, p: Point, k: i64) -> Point {
        Point::new(p.x + self.dir.0 * k, p.y + self.dir.1 * k)
    }

    /// Whether `q` lies no farther back along `dir` than `p`.
    fn ahead(&self, p: Point, q: Point) -> bool {
        (q.x - p.x) * self.dir.0 + (q.y - p.y) * self.dir.1 >= 0
    }

    /// The steps of `dir` that cover `d` nanometres.
    fn steps(&self, d: Nm) -> i64 {
        if self.dir.0 != 0 && self.dir.1 != 0 {
            // A diagonal step is √2 long.
            (d as f64 * core::f64::consts::FRAC_1_SQRT_2) as i64 + 1
        } else {
            d
        }
    }

    /// Where the pair comes together before its two pads, `off` either
    /// side of its centreline, and a point on from there, far enough that
    /// the centreline may turn by a right angle at it.
    fn joined(&self, pads: [Point; 2], off: Nm, corners: Corners) -> [Point; 2] {
        let (dx, dy) = self.dir;
        let d2 = dx * dx + dy * dy;
        let c = mid(pads[0], pads[1]);
        // How far each pad lies ahead of their middle, in steps, and how
        // far to its side, in nanometres.
        let ahead = |p: Point| ((p.x - c.x) * dx + (p.y - c.y) * dy).div_euclid(d2) + 1;
        let aside = |p: Point| {
            let a = ((p.y - c.y) * dx - (p.x - c.x) * dy).abs();
            if d2 == 2 {
                (a as f64 * core::f64::consts::FRAC_1_SQRT_2) as i64 + 1
            } else {
                a
            }
        };
        let step = if corners == Corners::Deg90 {
            0
        } else {
            (0..2)
                .map(|h| (aside(pads[h]) - off).abs())
                .max()
                .unwrap_or(0)
        };
        let level = (0..2)
            .map(|h| ahead(pads[h]) + self.steps(self.reach[h]))
            .max()
            .unwrap_or(0);
        let start = self.at(c, level + self.steps(step + SLACK));
        [start, self.at(start, self.steps(2 * off + SLACK))]
    }

    /// The half's way from its pad to `q`, where the pair has come
    /// together: straight along `dir`, then one leg at 45 degrees (or
    /// across, under right angles). `None` where that leaves less than
    /// `reach` straight.
    fn way(&self, h: usize, pad: Point, q: Point, corners: Corners) -> Option<Vec<Point>> {
        let (dx, dy) = self.dir;
        let v = (q.x - pad.x, q.y - pad.y);
        let k = if dx != 0 && dy != 0 {
            (v.0 * dx).min(v.1 * dy)
        } else {
            let along = v.0 * dx + v.1 * dy;
            let aside = (v.1 * dx - v.0 * dy).abs();
            if corners == Corners::Deg90 {
                along
            } else {
                along - aside
            }
        };
        if k < self.steps(self.reach[h]) {
            return None;
        }
        let mut out = vec![pad, self.at(pad, k)];
        if out[1] != q {
            out.push(q);
        }
        Some(out)
    }

    /// Whether `path`, from the pad out, still runs straight along `dir`
    /// for `reach`.
    fn kept(&self, h: usize, path: &[Point]) -> bool {
        let [a, b, ..] = path else {
            return false;
        };
        let v = (b.x - a.x, b.y - a.y);
        let k = (v.0 * self.dir.0).max(v.1 * self.dir.1);
        *b == self.at(*a, k) && k >= self.steps(self.reach[h])
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairRouted<K> {
    /// Each half's runs, in `nets`' order, layer by layer from the start.
    pub halves: [Vec<Run>; 2],
    /// Each half's vias: where, and its span.
    pub vias: [Vec<(Point, usize, usize)>; 2],
    pub shoved: Vec<(Movable<K>, Movable<K>)>,
    /// The centreline as walked.
    pub centreline: Vec<Point>,
    /// Each half's length off the centreline's offset: fan-outs and via
    /// stubs, nanometres.
    pub uncoupled: [Nm; 2],
}

/// The world without the pair's own nets' copper.
struct Without<'a, O> {
    base: &'a O,
    nets: [u32; 2],
}

impl<K: Clone, O: Obstacles<K>> Obstacles<K> for Without<'_, O> {
    fn near(&self, layer: usize, body: &Body, d: Nm) -> Vec<Item<K>> {
        self.base
            .near(layer, body, d)
            .into_iter()
            .filter(|i| i.net.is_none_or(|n| !self.nets.contains(&n)))
            .collect()
    }
}

/// Each obstacle's need: the larger of the two halves'.
struct Both<'a, C> {
    base: &'a C,
    nets: [u32; 2],
}

impl<K, C: Clearances<K>> Clearances<K> for Both<'_, C> {
    fn need(&self, _net: u32, other: &Item<K>, layer: usize) -> Nm {
        self.base
            .need(self.nets[0], other, layer)
            .max(self.base.need(self.nets[1], other, layer))
    }
    fn need_placing(
        &self,
        _net: u32,
        placing: crate::world::Placing,
        other: &Item<K>,
        layer: usize,
    ) -> Nm {
        self.base
            .need_placing(self.nets[0], placing, other, layer)
            .max(self.base.need_placing(self.nets[1], placing, other, layer))
    }
    fn lesser(
        &self,
        _net: u32,
        placing: crate::world::Placing,
        other: &Item<K>,
        layer: usize,
    ) -> Nm {
        self.base
            .lesser(self.nets[0], placing, other, layer)
            .max(self.base.lesser(self.nets[1], placing, other, layer))
    }
    fn has_lesser(&self) -> bool {
        self.base.has_lesser()
    }
    fn reach(&self) -> Nm {
        self.base.reach()
    }
}

fn mid(a: Point, b: Point) -> Point {
    Point::new(a.x + (b.x - a.x) / 2, a.y + (b.y - a.y) / 2)
}

fn round(v: f64) -> i64 {
    if v < 0.0 {
        -((-v + 0.5) as i64)
    } else {
        (v + 0.5) as i64
    }
}

/// `p` moved `d` along the left normal of `a→b`.
fn beside(a: Point, b: Point, p: Point, d: f64) -> Point {
    let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
    let l = ryu_math::sqrt(dx * dx + dy * dy);
    Point::new(p.x + round(-dy / l * d), p.y + round(dx / l * d))
}

fn length(pts: &[Point]) -> f64 {
    pts.windows(2).map(|s| seg_len(s[0], s[1])).sum()
}

/// One layer's stretch of the centreline.
struct Stretch {
    layer: usize,
    pts: Vec<Point>,
}

/// How much of its sides a corner's arc may take.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Arcs {
    /// All the corner before left.
    Whole,
    /// Half of each.
    Halves,
    /// No arc at all.
    Sharp,
}

/// Points and their corners' radii, kept in step: a point equal to the
/// one before is dropped with its radius.
#[derive(Default)]
struct Path {
    pts: Vec<Point>,
    radii: Vec<Nm>,
}

impl Path {
    fn push(&mut self, p: Point, r: Nm) {
        if self.pts.last() != Some(&p) {
            self.pts.push(p);
            self.radii.push(r);
        }
    }
}

/// The pair `ask` describes, or why it can't be made legal.
pub fn route_pair<K: Clone + Ord>(
    ask: &PairAsk,
    obstacles: &impl Obstacles<K>,
    clearances: &impl Clearances<K>,
) -> Result<PairRouted<K>, Refusal<K>> {
    let w_at = |l: usize| ask.width.get(l).copied().unwrap_or(ask.width[0]);
    let g_at = |l: usize| ask.gap.get(l).copied().unwrap_or(ask.gap[0]);
    let without = Without {
        base: obstacles,
        nets: ask.nets,
    };
    let both = Both {
        base: clearances,
        nets: ask.nets,
    };
    // The centreline, stretch by stretch, from the start's midpoint; or,
    // where an end's pads lie more than four pitches apart (a part whose
    // two pins are far apart, with something between them), from the
    // waypoint nearest that end, the pads joined by fan-outs.
    let spread = |a: Point, b: Point| {
        let pitch = (w_at(ask.layer) + g_at(ask.layer)) as i128;
        let (dx, dy) = ((a.x - b.x) as i128, (a.y - b.y) as i128);
        dx * dx + dy * dy > 16 * pitch * pitch
    };
    let mut steps: Vec<Step> = ask.steps.clone();
    let off_on = |l: usize| (w_at(l) + g_at(l)) / 2 + 1;
    let mut start = mid(ask.from[0], ask.from[1]);
    // A way out of the pads joined here is met by the centreline; with a
    // waypoint as its start, each pad's is its own.
    let mut out: Option<Point> = None;
    if spread(ask.from[0], ask.from[1])
        && let Some(Step::Through { at, .. }) = steps.first()
    {
        start = *at;
        steps.remove(0);
    } else if let Some(x) = &ask.leave {
        let [a, b] = x.joined(ask.from, off_on(ask.layer), ask.corners);
        start = a;
        out = Some(b);
    }
    let mut end = mid(ask.to[0], ask.to[1]);
    let mut into: Option<Point> = None;
    let last_layer = steps
        .iter()
        .rev()
        .find_map(|s| match s {
            Step::Via { layer, .. } => Some(*layer),
            Step::Through { .. } => None,
        })
        .unwrap_or(ask.layer);
    if spread(ask.to[0], ask.to[1])
        && let Some(Step::Through { at, .. }) = steps.last()
    {
        end = *at;
        steps.pop();
    } else if let Some(x) = &ask.arrive {
        let [a, b] = x.joined(ask.to, off_on(last_layer), ask.corners);
        end = a;
        into = Some(b);
    }
    // Where the pair has come together, its next point lies on ahead.
    let at_of = |s: &Step| match s {
        Step::Through { at, .. } | Step::Via { at, .. } => *at,
    };
    for (exit, met, pad, next) in [
        (
            &ask.leave,
            out,
            ask.from[0],
            steps.first().map_or(end, at_of),
        ),
        (
            &ask.arrive,
            into,
            ask.to[0],
            steps.last().map_or(start, at_of),
        ),
    ] {
        if let (Some(x), Some(p)) = (exit, met)
            && !x.ahead(p, next)
        {
            return Err(Refusal::NoExit { at: pad });
        }
    }
    let mut stretches = vec![Stretch {
        layer: ask.layer,
        pts: core::iter::once(start).chain(out).collect(),
    }];
    let mut via_at: Vec<(Point, usize, usize)> = Vec::new();
    let add = |s: &mut Stretch, to: Point, posture: Posture| {
        let from = *s.pts.last().expect("a start");
        s.pts
            .extend(leg(from, to, posture, ask.corners).into_iter().skip(1));
    };
    for step in &steps {
        match step {
            Step::Through { at, posture } => add(
                stretches.last_mut().expect("a stretch"),
                *at,
                posture.unwrap_or(ask.posture),
            ),
            Step::Via { at, near: true, .. } => return Err(Refusal::Unsettled { at: *at }),
            Step::Via {
                at, layer, span, ..
            } => {
                let cur = stretches.last_mut().expect("a stretch");
                add(cur, *at, ask.posture);
                let (lo, hi) = span.unwrap_or((cur.layer.min(*layer), cur.layer.max(*layer)));
                via_at.push((*at, lo, hi));
                stretches.push(Stretch {
                    layer: *layer,
                    pts: vec![*at],
                });
            }
        }
    }
    let tail = stretches.last_mut().expect("a stretch");
    add(tail, into.unwrap_or(end), ask.posture);
    if into.is_some() {
        tail.pts.push(end);
    }
    // Each stretch walked as one track of the pair's whole width.
    let mut walked: Vec<Stretch> = Vec::new();
    for s in &stretches {
        if s.pts.len() < 2 {
            return Err(Refusal::Unsettled { at: s.pts[0] });
        }
        // Walked 6 nm a side wider than the pair: each half's offset is
        // rounded (up to 2 nm) and may grow by up to 4 nm for the gap, so
        // its outer edge can't pass what the walk cleared.
        let whole = 2 * w_at(s.layer) + g_at(s.layer) + 12;
        let cap = (length(&s.pts) * ask.detour_factor.max(1) as f64) as Nm + 1;
        let pts = match ask.mode {
            Mode::Shove => walk(
                &s.pts,
                s.layer,
                ask.nets[0],
                whole,
                &FixedOnly(&without),
                &both,
                cap,
                &mut std::iter::empty(),
                Turns::of(ask.corners),
            )?,
            Mode::Walkaround => walk(
                &s.pts,
                s.layer,
                ask.nets[0],
                whole,
                &without,
                &both,
                cap,
                &mut std::iter::empty(),
                Turns::of(ask.corners),
            )?,
            Mode::Strict => {
                for seg in s.pts.windows(2) {
                    let body = Body::stroke(seg[0], seg[1], whole);
                    if let Some(it) = without
                        .near(s.layer, &body, both.reach())
                        .into_iter()
                        .filter(|i| i.blocks.stops(Placing::Track))
                        .find(|i| {
                            measure::closer(
                                &body,
                                &i.body,
                                both.need_placing(ask.nets[0], Placing::Track, i, s.layer),
                            ) != Verdict::No
                        })
                    {
                        // The pair walks as one track of its whole width,
                        // whose room is no figure of either half's.
                        return Err(Refusal::blocked(it.key));
                    }
                }
                s.pts.clone()
            }
        };
        walked.push(Stretch {
            layer: s.layer,
            pts,
        });
    }
    let centreline: Vec<Point> = walked.iter().flat_map(|s| s.pts.iter().copied()).collect();
    // Sides: the half whose start pad lies left of the first leg takes the
    // left offset; at the end, the same half must lie left of the last.
    let first = &walked[0].pts;
    let last = &walked.last().expect("a stretch").pts;
    let side = |a: Point, b: Point, p: Point| orient(a, b, p).signum();
    let s0 = [
        side(first[0], first[1], ask.from[0]),
        side(first[0], first[1], ask.from[1]),
    ];
    if s0[0] == 0 || s0[1] == 0 || s0[0] == s0[1] {
        return Err(Refusal::Unsettled { at: start });
    }
    let (ea, eb) = (last[last.len() - 2], last[last.len() - 1]);
    let s1 = [side(ea, eb, ask.to[0]), side(ea, eb, ask.to[1])];
    if s1[0] == 0 || s1[1] == 0 || s1[0] == s1[1] {
        return Err(Refusal::Unsettled { at: end });
    }
    if s1[0] != s0[0] {
        return Err(Refusal::Crossed { at: mid(ea, eb) });
    }
    // A half's way from its pad to the pair: a leg, or straight out first,
    // to where the pair is joined (`met`) or by a leg of its own.
    let fan = |exit: &Option<Exit>, met: bool, h: usize, pad: Point, q: Point| {
        let Some(x) = exit else {
            return Ok(leg(pad, q, ask.posture, ask.corners));
        };
        if met {
            return x
                .way(h, pad, q, ask.corners)
                .ok_or(Refusal::NoExit { at: pad });
        }
        // The pair begins at a waypoint nearer than the straight run
        // reaches: the leg would double back.
        let bend = x.at(pad, x.steps(x.reach[h]));
        if !x.ahead(bend, q) {
            return Err(Refusal::NoExit { at: pad });
        }
        let mut f = vec![pad];
        f.extend(leg(bend, q, ask.posture, ask.corners));
        Ok(f)
    };
    // The halves at an offset of half the pitch plus `extra` nanometres:
    // their runs, vias and uncoupled lengths.
    type Built = ([Vec<Run>; 2], [Vec<(Point, usize, usize)>; 2], [f64; 2]);
    let build = |extra: i64, arcs: Arcs| -> Result<Built, Refusal<K>> {
        let mut offs = Vec::new();
        for s in &walked {
            let off = (w_at(s.layer) + g_at(s.layer)) as f64 / 2.0 + extra as f64;
            let a = crate::offset::polyline(&s.pts, off)
                .map_err(|i| Refusal::NoTurn { at: s.pts[i] })?;
            let b = crate::offset::polyline(&s.pts, -off)
                .map_err(|i| Refusal::NoTurn { at: s.pts[i] })?;
            offs.push((off, [a, b]));
        }
        let mut halves: [Vec<Run>; 2] = [Vec::new(), Vec::new()];
        let mut vias: [Vec<(Point, usize, usize)>; 2] = [Vec::new(), Vec::new()];
        let mut uncoupled = [0f64; 2];
        for h in 0..2 {
            // Left is the + offset; `sign` says which this half takes.
            let sign = s0[h] as f64;
            let mut prev_via: Option<Point> = None;
            for (k, s) in walked.iter().enumerate() {
                let w = w_at(s.layer);
                let off = offs[k].0 * sign;
                let pts = &offs[k].1[if sign > 0.0 { 0 } else { 1 }];
                let mut path = Path::default();
                // Into this stretch: from the start pad by a fan-out, or from
                // the via before by a stub.
                match prev_via {
                    None => {
                        let f = fan(&ask.leave, out.is_some(), h, ask.from[h], pts[0])?;
                        let fw = if f.len() > 1 {
                            let cap = (length(&f) * 3.0) as Nm + 1;
                            walk(
                                &f,
                                s.layer,
                                ask.nets[h],
                                w,
                                obstacles,
                                clearances,
                                cap,
                                &mut std::iter::empty(),
                                Turns::of(ask.corners),
                            )?
                        } else {
                            f
                        };
                        if ask.leave.is_some_and(|x| !x.kept(h, &fw)) {
                            return Err(Refusal::NoExit { at: ask.from[h] });
                        }
                        uncoupled[h] += length(&fw);
                        for p in fw {
                            path.push(p, ask.radius);
                        }
                    }
                    Some(v) => {
                        uncoupled[h] += seg_len(v, pts[0]);
                        path.push(v, ask.radius);
                    }
                }
                // The coupled stretch, its corners concentric with the
                // centreline's: tighter on a turn's inside.
                for (i, p) in pts.iter().enumerate() {
                    let r = if i == 0 || i + 1 == pts.len() {
                        ask.radius
                    } else {
                        let turn = orient(s.pts[i - 1], s.pts[i], s.pts[i + 1]).signum() as f64;
                        round(ask.radius as f64 - turn * off).max(1)
                    };
                    path.push(*p, r);
                }
                // Out of this stretch: to the next via by a stub, or to the
                // end pad by a fan-out.
                if k + 1 < walked.len() {
                    let (c, lo, hi) = via_at[k];
                    let into = s.pts[s.pts.len() - 2];
                    let v = beside(into, c, c, sign * ask.via_pitch as f64 / 2.0);
                    uncoupled[h] += seg_len(*path.pts.last().expect("points"), v);
                    path.push(v, ask.radius);
                    vias[h].push((v, lo, hi));
                    prev_via = Some(v);
                } else {
                    let from = *path.pts.last().expect("points");
                    let f = match &ask.arrive {
                        None => leg(from, ask.to[h], ask.posture, ask.corners),
                        some => {
                            let mut f = fan(some, into.is_some(), h, ask.to[h], from)?;
                            f.reverse();
                            f
                        }
                    };
                    let fw = if f.len() > 1 {
                        let cap = (length(&f) * 3.0) as Nm + 1;
                        walk(
                            &f,
                            s.layer,
                            ask.nets[h],
                            w,
                            obstacles,
                            clearances,
                            cap,
                            &mut std::iter::empty(),
                            Turns::of(ask.corners),
                        )?
                    } else {
                        f
                    };
                    if let Some(x) = ask.arrive {
                        let back: Vec<Point> = fw.iter().rev().copied().collect();
                        if !x.kept(h, &back) {
                            return Err(Refusal::NoExit { at: ask.to[h] });
                        }
                    }
                    uncoupled[h] += length(&fw);
                    for p in fw {
                        path.push(p, ask.radius);
                    }
                }
                let ops = if ask.corners == Corners::Arc && arcs != Arcs::Sharp {
                    crate::corner::rounded_ops_within(
                        &path.pts,
                        |i| path.radii.get(i).copied().unwrap_or(ask.radius),
                        arcs == Arcs::Halves,
                    )
                } else {
                    crate::corner::lines(&path.pts)
                };
                halves[h].push(Run {
                    layer: s.layer,
                    width: w,
                    start: path.pts[0],
                    edges: crate::corner::edges(path.pts[0], &ops),
                    ops,
                    pts: path.pts,
                });
            }
        }
        Ok((halves, vias, uncoupled))
    };
    // Grown a nanometre at a time (up to four) until the two halves, as
    // drawn (arcs included), are exactly a gap apart on every layer.
    let apart = |halves: &[Vec<Run>; 2]| {
        halves[0].iter().all(|a| {
            halves[1].iter().filter(|b| b.layer == a.layer).all(|b| {
                measure::closer(
                    &stroke_body(&a.edges, a.width),
                    &stroke_body(&b.edges, b.width),
                    g_at(a.layer),
                ) == Verdict::No
            })
        })
    };
    let drawn = |arcs: Arcs| -> Result<Built, Refusal<K>> {
        let mut extra = 0;
        loop {
            let b = build(extra, arcs)?;
            if extra >= 4 || apart(&b.0) {
                return Ok(b);
            }
            extra += 1;
        }
    };
    // An arc cuts inside its corner, so it can come nearer an obstacle than
    // the corner the walk cleared (ryueda 27.D): then no arc takes more
    // than half a side, then none is laid. As first drawn where not even
    // sharp corners clear, for the caller's own check to judge.
    let clear = |b: &Built| {
        (0..2).all(|h| {
            b.0[h].iter().all(|r| {
                if ask.mode == Mode::Shove {
                    let fixed = FixedOnly(obstacles);
                    edges_clear(&r.edges, r.layer, ask.nets[h], r.width, &fixed, clearances)
                } else {
                    edges_clear(
                        &r.edges,
                        r.layer,
                        ask.nets[h],
                        r.width,
                        obstacles,
                        clearances,
                    )
                }
            })
        })
    };
    let first = drawn(Arcs::Whole)?;
    let (halves, vias, uncoupled) = if ask.corners != Corners::Arc || clear(&first) {
        first
    } else {
        [Arcs::Halves, Arcs::Sharp]
            .into_iter()
            .filter_map(|a| drawn(a).ok())
            .find(clear)
            .unwrap_or(first)
    };
    // Shove: both halves and their vias push as one placed set.
    let mut shoved = Vec::new();
    if ask.mode == Mode::Shove {
        let mut placed: Vec<Pusher> = Vec::new();
        for h in 0..2 {
            for r in &halves[h] {
                placed.push(Pusher {
                    net: ask.nets[h],
                    layer: r.layer,
                    segs: r.pts.windows(2).map(|s| (s[0], s[1])).collect(),
                    half: (r.width + 1) / 2,
                    body: stroke_body(&r.edges, r.width),
                    what: Placing::Track,
                });
            }
            for &(at, lo, hi) in &vias[h] {
                for l in lo..=hi {
                    placed.push(Pusher {
                        net: ask.nets[h],
                        layer: l,
                        segs: vec![(at, at)],
                        half: (ask.via_diameter + 1) / 2,
                        body: Body::stroke(at, at, ask.via_diameter),
                        what: Placing::NEW_VIA,
                    });
                }
            }
        }
        let mut trial = crate::trial::Trial::new(obstacles);
        crate::shove::shove(placed, &mut trial, clearances, ask.caps)?;
        shoved = trial.moved();
    }
    Ok(PairRouted {
        halves,
        vias,
        shoved,
        centreline,
        uncoupled: [round(uncoupled[0]), round(uncoupled[1])],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Flat, Pads, pad};
    use ryu_board::geom::{Edge, Point as P};

    fn ask(from: [P; 2], to: [P; 2], steps: Vec<Step>, corners: Corners) -> PairAsk {
        PairAsk {
            nets: [1, 2],
            from,
            to,
            leave: None,
            arrive: None,
            layer: 0,
            steps,
            corners,
            posture: Posture::Straight,
            radius: 1_000_000,
            width: vec![200_000; 2],
            gap: vec![150_000; 2],
            via_diameter: 600_000,
            via_pitch: 750_000,
            detour_factor: 3,
            mode: Mode::Walkaround,
            caps: Caps::DEFAULT,
        }
    }

    fn halves_apart<K: Clone + Ord>(r: &PairRouted<K>, gap: i64) {
        for l in 0..2 {
            for a in r.halves[0].iter().filter(|x| x.layer == l) {
                for b in r.halves[1].iter().filter(|x| x.layer == l) {
                    let (ba, bb) = (
                        stroke_body(&a.edges, a.width),
                        stroke_body(&b.edges, b.width),
                    );
                    assert_eq!(
                        measure::closer(&ba, &bb, gap),
                        Verdict::No,
                        "halves closer than {gap}: {:?} {:?}",
                        a.pts,
                        b.pts
                    );
                }
            }
        }
    }

    fn straight() -> ([P; 2], [P; 2]) {
        (
            [P::new(0, 175_000), P::new(0, -175_000)],
            [P::new(10_000_000, 175_000), P::new(10_000_000, -175_000)],
        )
    }

    #[test]
    fn a_straight_pair_holds_its_gap_exactly() {
        let (w, c) = (Pads(vec![]), Flat(100_000));
        let (from, to) = straight();
        let r = route_pair(&ask(from, to, vec![], Corners::Deg45), &w, &c).unwrap();
        // Net 1 starts left of the first leg (above it): it takes the left.
        assert_eq!(
            r.halves[0][0].pts,
            [P::new(0, 175_000), P::new(10_000_000, 175_000)]
        );
        halves_apart(&r, 150_000);
        assert_eq!(r.uncoupled, [0, 0]);
    }

    #[test]
    fn a_pair_turning_at_45_and_on_arcs_holds_its_gap() {
        let (w, c) = (Pads(vec![]), Flat(100_000));
        for corners in [Corners::Deg45, Corners::Arc] {
            let r = route_pair(
                &ask(
                    [P::new(0, 175_000), P::new(0, -175_000)],
                    [P::new(14_000_000, 5_175_000), P::new(14_000_000, 4_825_000)],
                    vec![
                        Step::Through {
                            at: P::new(4_000_000, 0),
                            posture: None,
                        },
                        Step::Through {
                            at: P::new(9_000_000, 5_000_000),
                            posture: None,
                        },
                    ],
                    corners,
                ),
                &w,
                &c,
            )
            .unwrap();
            halves_apart(&r, 150_000);
            if corners == Corners::Arc {
                // Concentric: the coupled corners' arcs share their centres,
                // within the few nanometres an arc through three rounded
                // points moves its centre.
                let arc_centres = |h: &Vec<Run>| -> Vec<P> {
                    h.iter()
                        .flat_map(|r| r.edges.iter())
                        .filter_map(|e| match e {
                            Edge::Arc(a) => Some(a.centre),
                            _ => None,
                        })
                        .collect()
                };
                let (a, b) = (arc_centres(&r.halves[0]), arc_centres(&r.halves[1]));
                assert!(
                    a.iter().any(|x| b
                        .iter()
                        .any(|y| (x.x - y.x).abs() <= 16 && (x.y - y.y).abs() <= 16)),
                    "{a:?} {b:?}"
                );
            }
        }
    }

    #[test]
    fn crossed_pads_at_the_far_end_are_refused_with_a_place() {
        let (w, c) = (Pads(vec![]), Flat(100_000));
        let (from, to) = straight();
        let e = route_pair(&ask(from, [to[1], to[0]], vec![], Corners::Deg45), &w, &c).unwrap_err();
        assert!(
            matches!(e, Refusal::Crossed { at } if at == P::new(5_000_000, 0)),
            "{e:?}"
        );
    }

    #[test]
    fn pads_in_line_with_the_first_leg_are_unsettled() {
        let (w, c) = (Pads(vec![]), Flat(100_000));
        let (_, to) = straight();
        let e = route_pair(
            &ask(
                [P::new(0, 0), P::new(350_000, 0)],
                to,
                vec![],
                Corners::Deg45,
            ),
            &w,
            &c,
        )
        .unwrap_err();
        assert!(matches!(e, Refusal::Unsettled { .. }), "{e:?}");
    }

    #[test]
    fn a_via_step_places_two_vias_across_the_pair() {
        let (w, c) = (Pads(vec![]), Flat(100_000));
        let (from, to) = straight();
        let r = route_pair(
            &ask(
                from,
                to,
                vec![Step::Via {
                    at: P::new(5_000_000, 0),
                    near: false,
                    layer: 1,
                    span: None,
                }],
                Corners::Deg45,
            ),
            &w,
            &c,
        )
        .unwrap();
        assert_eq!(r.vias[0], vec![(P::new(5_000_000, 375_000), 0, 1)]);
        assert_eq!(r.vias[1], vec![(P::new(5_000_000, -375_000), 0, 1)]);
        assert!(r.halves[0].iter().any(|x| x.layer == 1));
        halves_apart(&r, 150_000);
    }

    #[test]
    fn spread_pads_are_joined_from_the_nearest_waypoint() {
        // The end pads 5 mm apart with a pad of net 9 between them: the
        // centreline ends at the last waypoint, fan-outs reach the pads.
        let (w, c) = (Pads(vec![pad(7, 10_000_000, 0)]), Flat(100_000));
        let r = route_pair(
            &ask(
                [P::new(0, 175_000), P::new(0, -175_000)],
                [
                    P::new(10_000_000, 2_500_000),
                    P::new(10_000_000, -2_500_000),
                ],
                vec![Step::Through {
                    at: P::new(7_000_000, 0),
                    posture: None,
                }],
                Corners::Deg45,
            ),
            &w,
            &c,
        )
        .unwrap();
        assert_eq!(*r.centreline.last().unwrap(), P::new(7_000_000, 0));
        assert_eq!(
            *r.halves[0].last().unwrap().pts.last().unwrap(),
            P::new(10_000_000, 2_500_000)
        );
        assert!(r.uncoupled[0] > 2_000_000, "{:?}", r.uncoupled);
        halves_apart(&r, 150_000);
    }

    /// The fuzzer's crash-17da6178: a pair on arcs between three pads.
    #[test]
    fn a_pair_on_arcs_stays_clear_of_pads() {
        let pad = |key: u32, x: i64, y: i64| Item {
            key,
            net: Some(30),
            layer: 0,
            fixed: true,
            blocks: crate::world::Blocks::All,
            body: Body::stroke(P::new(x, y), P::new(x + 500_000, y), 600_000),
        };
        let w = Pads(vec![
            pad(200, 8_900_000, 5_200_000),
            pad(201, 3_200_000, 2_100_000),
            pad(202, 12_200_000, 6_400_000),
        ]);
        let c = Flat(150_000);
        let (wd, g) = (308_000, 354_000);
        let half = (wd + g) / 2;
        let a = PairAsk {
            nets: [1, 40],
            from: [
                P::new(15_700_000, 1_100_000 + half),
                P::new(15_700_000, 1_100_000 - half),
            ],
            to: [
                P::new(1_100_000, 5_500_000 + half),
                P::new(1_100_000, 5_500_000 - half),
            ],
            leave: None,
            arrive: None,
            layer: 0,
            steps: vec![],
            corners: Corners::Arc,
            posture: Posture::Straight,
            radius: 3 * (wd + g),
            width: vec![wd; 2],
            gap: vec![g; 2],
            via_diameter: 600_000,
            via_pitch: 600_000 + g,
            detour_factor: 3,
            mode: Mode::Walkaround,
            caps: Caps::DEFAULT,
        };
        if let Ok(r) = route_pair(&a, &w, &c) {
            for (h, run) in r
                .halves
                .iter()
                .enumerate()
                .flat_map(|(h, x)| x.iter().map(move |r| (h, r)))
            {
                let body = stroke_body(&run.edges, run.width);
                for p in &w.0 {
                    let d = measure::distance(&body, &p.body);
                    assert_eq!(
                        measure::closer(&body, &p.body, 150_000),
                        Verdict::No,
                        "half {h} {:?} pad {}: {d:?}",
                        run.pts,
                        p.key
                    );
                }
            }
        }
    }

    #[test]
    fn a_pair_walks_round_a_pad_as_one() {
        // A pad of net 9 just above the straight path: the pair goes round
        // it below, both halves together.
        let (w, c) = (Pads(vec![pad(7, 5_000_000, 600_000)]), Flat(100_000));
        let (from, to) = straight();
        let r = route_pair(&ask(from, to, vec![], Corners::Deg45), &w, &c).unwrap();
        halves_apart(&r, 150_000);
        assert!(
            r.centreline.iter().any(|p| p.y < 0),
            "went below the pad: {:?}",
            r.centreline
        );
    }

    /// #2001: asked for ways out, each half runs straight out of its pad
    /// for the reach, whether the pads stand wider than the pair or
    /// closer, level or not, and the gap still holds.
    #[test]
    fn a_pair_leaves_its_pads_straight() {
        let (w, c) = (Pads(vec![]), Flat(100_000));
        for corners in [Corners::Deg45, Corners::Arc, Corners::Deg90] {
            for (a, b) in [
                (600_000, -600_000),
                (100_000, -100_000),
                (175_000, -175_000),
            ] {
                for slant in [0, 90_001] {
                    // Out along x at the start, down along y at the end.
                    let from = [P::new(slant, a), P::new(0, b)];
                    let to = [
                        P::new(9_000_000 + a, 7_000_000),
                        P::new(9_000_000 + b, 7_000_000 + slant),
                    ];
                    let mut k = ask(from, to, vec![], corners);
                    k.radius = 600_000;
                    let (leave, arrive) = (
                        Exit {
                            dir: (1, 0),
                            reach: [500_000, 450_000],
                        },
                        Exit {
                            dir: (0, -1),
                            reach: [400_000; 2],
                        },
                    );
                    (k.leave, k.arrive) = (Some(leave), Some(arrive));
                    // The half left of the way out is right of the way in.
                    k.to.swap(0, 1);
                    let r = match route_pair(&k, &w, &c) {
                        Err(Refusal::Crossed { .. }) => {
                            k.to.swap(0, 1);
                            route_pair(&k, &w, &c)
                        }
                        r => r,
                    }
                    .unwrap_or_else(|e| panic!("{corners:?} {a} {slant}: {e:?}"));
                    // Pads nearer than the pitch hold their own tracks
                    // nearer, straight or not.
                    if a >= 175_000 {
                        halves_apart(&r, 150_000);
                    }
                    for (h, start) in from.iter().enumerate() {
                        let pts = &r.halves[h][0].pts;
                        let out = pts[1];
                        assert_eq!(out.y, start.y, "{corners:?} {pts:?}");
                        assert!(out.x - start.x >= leave.reach[h], "{corners:?} {pts:?}");
                        let into = pts[pts.len() - 2];
                        assert_eq!(into.x, k.to[h].x, "{corners:?} {pts:?}");
                        assert!(k.to[h].y - into.y >= 400_000, "{corners:?} {pts:?}");
                    }
                }
            }
        }
    }

    /// Pads turned 45 degrees are left along their own axis.
    #[test]
    fn a_pair_leaves_turned_pads_along_their_axis() {
        let (w, c) = (Pads(vec![]), Flat(100_000));
        let from = [P::new(-300_001, 300_000), P::new(300_000, -300_000)];
        let to = [P::new(6_000_000, 8_000_000), P::new(6_600_000, 7_400_000)];
        let mut k = ask(from, to, vec![], Corners::Deg45);
        k.leave = Some(Exit {
            dir: (1, 1),
            reach: [500_000; 2],
        });
        k.arrive = Some(Exit {
            dir: (-1, -1),
            reach: [500_000; 2],
        });
        let r = route_pair(&k, &w, &c).unwrap();
        halves_apart(&r, 150_000);
        for h in 0..2 {
            let pts = &r.halves[h][0].pts;
            let v = (pts[1].x - from[h].x, pts[1].y - from[h].y);
            assert!(v.0 == v.1 && v.0 >= 353_553, "{pts:?}");
            let q = pts[pts.len() - 2];
            let v = (to[h].x - q.x, to[h].y - q.y);
            assert!(v.0 == v.1 && v.0 >= 353_553, "{pts:?}");
        }
    }

    /// A pad of another net where one half would run straight: refused
    /// here, so the caller lays it as it would be without.
    #[test]
    fn a_blocked_way_out_is_refused() {
        let (from, to) = straight();
        let mut block = pad(7, 500_000, 0);
        block.body = Body::stroke(P::new(500_000, 700_000), P::new(500_000, 700_000), 600_000);
        let (w, c) = (Pads(vec![block]), Flat(100_000));
        let mut k = ask(
            [P::new(0, 600_000), P::new(0, -600_000)],
            to,
            vec![],
            Corners::Deg45,
        );
        assert_ne!(k.from, from);
        k.leave = Some(Exit {
            dir: (1, 0),
            reach: [900_000; 2],
        });
        assert!(route_pair(&k, &w, &c).is_err());
    }
}
