//! One route (design 1036): legs between the caller's points, layer by
//! layer, vias where asked, fixed obstacles walked round (or refused in
//! strict mode), smoothed, cornered. The caller resolves anchors to
//! points and judges the result with its own DRC.

use ryu_board::geom::{Edge, Nm, Point};
use ryu_copper::measure::{self, Body, Verdict};

use crate::leg::{Corners, Posture, leg};
use crate::shove::{Caps, Pusher};
use crate::walk::{Beside, Refusal, Turns, collisions, seg_len, walk};
use crate::world::{Clearances, Item, Movable, Obstacles, Placing};

/// How other nets' copper is met (design 1036).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Movable copper is pushed aside; fixed copper is walked round.
    Shove,
    /// Everything is walked round.
    Walkaround,
    /// Anything in the way refuses.
    Strict,
}

/// A world's fixed items alone: what shove mode walks round.
pub(crate) struct FixedOnly<'a, O>(pub(crate) &'a O);

impl<K: Clone, O: Obstacles<K>> Obstacles<K> for FixedOnly<'_, O> {
    fn near(&self, layer: usize, body: &Body, d: Nm) -> Vec<Item<K>> {
        self.0
            .near(layer, body, d)
            .into_iter()
            .filter(|i| i.fixed)
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// A waypoint, with its own posture for the leg into it.
    Through { at: Point, posture: Option<Posture> },
    /// A via at `at` (or placed near it by the legaliser when `near`);
    /// the route goes on on `layer`. `span` is the via's first and last
    /// layers when wider than the change of layer (a through via where
    /// the fabricator drills nothing else, #1264); `None`, from the
    /// route's layer to `layer`.
    Via {
        at: Point,
        near: bool,
        layer: usize,
        span: Option<(usize, usize)>,
    },
}

#[derive(Clone, Debug)]
pub struct Ask {
    pub net: u32,
    pub from: Point,
    pub to: Point,
    pub layer: usize,
    pub steps: Vec<Step>,
    pub corners: Corners,
    pub posture: Posture,
    pub radius: Nm,
    /// The track's width on each copper layer.
    pub width: Vec<Nm>,
    pub via_diameter: Nm,
    pub grid: Nm,
    pub via_search: Nm,
    /// A run may be at most this many times its straight length.
    pub detour_factor: i64,
    pub mode: Mode,
    /// How much a shove may do.
    pub caps: Caps,
    /// Which via sites the legaliser prefers (ryueda 23.D), if any.
    pub via_prefer: Option<Prefer>,
    /// Which side of each obstacle whose sides are as short to go round,
    /// in turn: counterclockwise when true (ryueda 16.I). One past them is
    /// refused, naming both.
    pub sides: Vec<bool>,
}

/// A via site preference (ryueda 23.D): of the legaliser's nearest legal
/// sites, the first it passes (at, and the span's two ends) is taken
/// over a nearer one.
#[derive(Clone)]
pub struct Prefer(pub std::sync::Arc<dyn Fn(Point, usize, usize) -> bool + Send + Sync>);

impl std::fmt::Debug for Prefer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Prefer")
    }
}

/// A run of track on one layer: its steps from `start` as a file stores
/// them, and the edges they make.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub layer: usize,
    pub width: Nm,
    pub start: Point,
    pub ops: Vec<crate::corner::Op>,
    pub edges: Vec<Edge>,
    /// Its corner points before any corner is rounded: what a shove
    /// pushes with (an arc lies in the triangle of its tangents).
    pub pts: Vec<Point>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Routed<K> {
    pub runs: Vec<Run>,
    /// Each via: where, and its span's first and last layers.
    pub vias: Vec<(Point, usize, usize)>,
    /// Each object a shove moved: as the world has it, and now (ryueda 8.B).
    pub shoved: Vec<(Movable<K>, Movable<K>)>,
}

struct Leg {
    layer: usize,
    pts: Vec<Point>,
    /// Indices of points that stay where they are (waypoints).
    keep: Vec<usize>,
}

/// The route `ask` describes, or why it can't be made legal.
pub fn route<K: Clone + Ord>(
    ask: &Ask,
    obstacles: &impl Obstacles<K>,
    clearances: &impl Clearances<K>,
) -> Result<Routed<K>, Refusal<K>> {
    // Shoving, the objects the route stands on stay where they are: its
    // ends', and a via's at a step (ryueda 27.D, #2172). A push that needs
    // one fails there.
    let holds = if ask.mode == Mode::Shove {
        stands_on(ask, obstacles)
    } else {
        Vec::new()
    };
    let obstacles = &crate::held::Held::new(obstacles, &holds);
    let mut runs_pts: Vec<Leg> = Vec::new();
    let mut vias = Vec::new();
    let mut cur = Leg {
        layer: ask.layer,
        pts: vec![ask.from],
        keep: vec![0],
    };
    let add = |cur: &mut Leg, to: Point, posture: Posture| {
        let from = *cur.pts.last().expect("a start");
        cur.pts
            .extend(leg(from, to, posture, ask.corners).into_iter().skip(1));
        cur.keep.push(cur.pts.len() - 1);
    };
    for s in &ask.steps {
        match s {
            Step::Through { at, posture } => add(&mut cur, *at, posture.unwrap_or(ask.posture)),
            Step::Via {
                at,
                near,
                layer,
                span,
            } => {
                let (lo, hi) = span.unwrap_or((cur.layer.min(*layer), cur.layer.max(*layer)));
                let span: Vec<usize> = (lo..=hi).collect();
                let p = if *near {
                    match &ask.via_prefer {
                        Some(pf) => crate::via::place_via_preferring(
                            *at,
                            ask.grid,
                            ask.via_search,
                            ask.via_diameter,
                            &span,
                            ask.net,
                            obstacles,
                            clearances,
                            &|q| (pf.0)(q, lo, hi),
                        )?,
                        None => crate::via::place_via(
                            *at,
                            ask.grid,
                            ask.via_search,
                            ask.via_diameter,
                            &span,
                            ask.net,
                            obstacles,
                            clearances,
                        )?,
                    }
                } else {
                    *at
                };
                add(&mut cur, p, ask.posture);
                vias.push((
                    p,
                    *span.first().expect("a span"),
                    *span.last().expect("a span"),
                ));
                let next = Leg {
                    layer: *layer,
                    pts: vec![p],
                    keep: vec![0],
                };
                runs_pts.push(std::mem::replace(&mut cur, next));
            }
        }
    }
    add(&mut cur, ask.to, ask.posture);
    runs_pts.push(cur);

    let runs = match ask.mode {
        Mode::Shove => runs(ask, runs_pts, &FixedOnly(obstacles), obstacles, clearances)?,
        _ => runs(ask, runs_pts, obstacles, obstacles, clearances)?,
    };
    let mut shoved = Vec::new();
    if ask.mode == Mode::Shove {
        let mut placed: Vec<Pusher> = runs
            .iter()
            .map(|r| Pusher {
                net: ask.net,
                layer: r.layer,
                segs: r.pts.windows(2).map(|s| (s[0], s[1])).collect(),
                half: (r.width + 1) / 2,
                body: crate::world::stroke_body(&r.edges, r.width),
                what: Placing::Track,
            })
            .collect();
        for &(at, lo, hi) in &vias {
            for l in lo..=hi {
                placed.push(Pusher {
                    net: ask.net,
                    layer: l,
                    segs: vec![(at, at)],
                    half: (ask.via_diameter + 1) / 2,
                    body: Body::stroke(at, at, ask.via_diameter),
                    what: Placing::NEW_VIA,
                });
            }
        }
        let mut trial = crate::trial::Trial::new(obstacles);
        crate::shove::shove(placed, &mut trial, clearances, ask.caps)?;
        shoved = trial.moved();
    }
    Ok(Routed { runs, vias, shoved })
}

/// The movable objects of the route's own net its ends stand on, and its
/// steps, each on the layers it has there.
fn stands_on<K: Clone + Ord>(ask: &Ask, obstacles: &impl Obstacles<K>) -> Vec<K> {
    let mut at = vec![(ask.layer, ask.from)];
    let mut layer = ask.layer;
    for s in &ask.steps {
        match s {
            Step::Through { at: p, .. } => at.push((layer, *p)),
            Step::Via {
                at: p, layer: next, ..
            } => {
                at.push((layer, *p));
                at.push((*next, *p));
                layer = *next;
            }
        }
    }
    at.push((layer, ask.to));
    let mut keys: Vec<K> = (at.into_iter())
        .flat_map(|(l, p)| obstacles.near(l, &Body::point(p), 0))
        .filter(|i| i.net == Some(ask.net) && !i.fixed)
        .map(|i| i.key)
        .collect();
    keys.sort();
    keys.dedup();
    keys
}

/// Each leg's run: walked round what `view` holds (or refused at it in
/// strict mode), smoothed, cornered.
fn runs<K: Clone + Ord>(
    ask: &Ask,
    legs: Vec<Leg>,
    obstacles: &impl Obstacles<K>,
    all: &impl Obstacles<K>,
    clearances: &impl Clearances<K>,
) -> Result<Vec<Run>, Refusal<K>> {
    let width = |l: usize| ask.width.get(l).copied().unwrap_or(ask.width[0]);
    let mut runs = Vec::new();
    let mut sides = ask.sides.iter().copied();
    for r in legs {
        let w = width(r.layer);
        let pts = if ask.mode == Mode::Strict {
            for s in r.pts.windows(2) {
                if let Some((it, need)) =
                    collisions(s[0], s[1], r.layer, ask.net, w, obstacles, clearances)
                        .into_iter()
                        .min_by(|a, b| a.0.key.cmp(&b.0.key))
                {
                    return Err(Refusal::Blocked {
                        beside: Beside::of(&r.pts, r.layer, ask.net, w, &it, need),
                        by: it.key,
                        narrowest: None,
                    });
                }
            }
            r.pts.clone()
        } else {
            let straight: f64 = r.pts.windows(2).map(|s| seg_len(s[0], s[1])).sum();
            let cap = (straight * ask.detour_factor.max(1) as f64) as Nm + 1;
            walk(
                &r.pts,
                r.layer,
                ask.net,
                w,
                obstacles,
                clearances,
                cap,
                &mut sides,
                Turns::of(ask.corners),
            )?
        };
        // Waypoints keep their places: find them again in the walked path.
        let kept: Vec<usize> = pts
            .iter()
            .enumerate()
            .filter(|(_, p)| r.keep.iter().any(|&k| r.pts[k] == **p))
            .map(|(i, _)| i)
            .collect();
        // A cut never crosses a movable track's or via's centreline: the
        // shove would refuse it (`Crosses`, ryueda 24.A). Copper that only
        // overlaps the cut is pushed aside as before, so this turns a
        // refusal into a route and never changes one that succeeds.
        let crosses = |a: Point, b: Point| {
            let body = Body::stroke(a, b, w);
            all.near(r.layer, &body, 1).into_iter().any(|i| {
                if i.fixed || i.net == Some(ask.net) || !i.blocks.stops(Placing::Track) {
                    return false;
                }
                match all.movable(&i.key) {
                    Some(Movable::Track { pts, layer, .. }) => {
                        layer == r.layer
                            && pts.windows(2).any(|s| crate::shove::meet(a, b, s[0], s[1]))
                    }
                    Some(Movable::Via { at, .. }) => crate::shove::meet(a, b, at, at),
                    None => false,
                }
            })
        };
        let clear = |window: &[Point]| {
            window.windows(2).all(|s| {
                collisions(s[0], s[1], r.layer, ask.net, w, obstacles, clearances).is_empty()
                    && !crosses(s[0], s[1])
            })
        };
        let pts = match Turns::of(ask.corners) {
            Turns::Eighths => crate::smooth::smooth(&pts, &kept, clear),
            Turns::Right => crate::smooth::square(&pts, &kept, clear),
        };
        let straight = crate::corner::lines(&pts);
        let ops = if ask.corners == Corners::Arc {
            let rounded = crate::corner::rounded_ops(&pts, ask.radius);
            // A rounded corner must stay clear too; where it doesn't, the
            // run keeps its sharp corners.
            let e = crate::corner::edges(pts[0], &rounded);
            if edges_clear(&e, r.layer, ask.net, w, obstacles, clearances) {
                rounded
            } else {
                straight
            }
        } else {
            straight
        };
        runs.push(Run {
            layer: r.layer,
            width: w,
            start: pts[0],
            edges: crate::corner::edges(pts[0], &ops),
            ops,
            pts,
        });
    }
    Ok(runs)
}

/// Whether every edge (arcs judged as their exact strokes) clears the
/// other nets.
pub fn edges_clear<K: Clone>(
    edges: &[Edge],
    layer: usize,
    net: u32,
    w: Nm,
    obstacles: &impl Obstacles<K>,
    clearances: &impl Clearances<K>,
) -> bool {
    edges_blocker(edges, layer, net, w, obstacles, clearances).is_none()
}

/// The first item another net's that an edge comes too close to, edges
/// in order and each edge's items as `obstacles` lists them; `None` when
/// every edge clears (ryueda 15.E, #1265: what blocks a meander).
pub fn edges_blocker<K: Clone>(
    edges: &[Edge],
    layer: usize,
    net: u32,
    w: Nm,
    obstacles: &impl Obstacles<K>,
    clearances: &impl Clearances<K>,
) -> Option<K> {
    edges.iter().find_map(|e| {
        let body = crate::world::stroke_body(&[*e], w);
        obstacles
            .near(layer, &body, clearances.reach())
            .into_iter()
            .filter(|i| i.net != Some(net))
            .filter(|i| i.blocks.stops(crate::world::Placing::Track))
            .find(|i| {
                measure::closer(
                    &body,
                    &i.body,
                    clearances.need_placing(net, crate::world::Placing::Track, i, layer),
                ) != Verdict::No
            })
            .map(|i| i.key)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Flat, Pads, Tracks, flat_track, pad};
    use ryu_board::geom::Point as P;

    fn ask(strict: bool, steps: Vec<Step>, to: P) -> Ask {
        Ask {
            net: 1,
            from: P::new(0, 0),
            to,
            layer: 0,
            steps,
            corners: Corners::Deg45,
            posture: Posture::Straight,
            radius: 0,
            width: vec![200_000; 4],
            via_diameter: 600_000,
            grid: 50_000,
            via_search: 2_000_000,
            sides: Vec::new(),
            via_prefer: None,
            detour_factor: 3,
            mode: if strict {
                Mode::Strict
            } else {
                Mode::Walkaround
            },
            caps: Caps::DEFAULT,
        }
    }

    #[test]
    fn edges_blocker_is_the_first_item_too_close() {
        // Two edges along y = 0; pad 3 sits on the first, pad 7 on the
        // second: the first edge's is named, whatever the list's order.
        let e = [
            Edge::line(P::new(0, 0), P::new(4_000_000, 0)),
            Edge::line(P::new(4_000_000, 0), P::new(10_000_000, 0)),
        ];
        let w = Pads(vec![pad(7, 8_000_000, 0), pad(3, 2_000_000, 0)]);
        assert_eq!(
            edges_blocker(&e, 0, 1, 200_000, &w, &Flat(150_000)),
            Some(3)
        );
        assert!(!edges_clear(&e, 0, 1, 200_000, &w, &Flat(150_000)));
        // Its own net's copper never blocks, nor does a far pad.
        let own = Pads(vec![pad(3, 2_000_000, 0)]);
        assert_eq!(edges_blocker(&e, 0, 9, 200_000, &own, &Flat(150_000)), None);
        let far = Pads(vec![pad(3, 2_000_000, 5_000_000)]);
        assert_eq!(edges_blocker(&e, 0, 1, 200_000, &far, &Flat(150_000)), None);
        assert!(edges_clear(&e, 0, 1, 200_000, &far, &Flat(150_000)));
    }

    /// An obstacle square on the line is as short round either side: named
    /// both, and each taken when asked.
    #[test]
    fn a_side_asked_for_is_taken_where_both_are_as_short() {
        let w = Pads(vec![pad(3, 4_000_000, 0)]);
        let mut a = ask(false, Vec::new(), P::new(8_000_000, 0));
        let go = |a: &Ask| route(a, &w, &Flat(150_000));
        assert!(matches!(go(&a), Err(Refusal::Ambiguous { by: 3, .. })));
        let mut ys = Vec::new();
        for side in [true, false] {
            a.sides = vec![side];
            let r = go(&a).unwrap();
            ys.push(
                r.runs[0]
                    .pts
                    .iter()
                    .map(|p| p.y)
                    .fold(0, |m, y| if y.abs() > i64::abs(m) { y } else { m }),
            );
        }
        assert_eq!(ys[0], -ys[1]);
        assert_ne!(ys[0], 0);
        // Two in a row take one each.
        let w = Pads(vec![pad(3, 4_000_000, 0), pad(4, 12_000_000, 0)]);
        let mut a = ask(false, Vec::new(), P::new(16_000_000, 0));
        a.sides = vec![true];
        assert!(matches!(
            route(&a, &w, &Flat(150_000)),
            Err(Refusal::Ambiguous { by: 4, .. })
        ));
        a.sides.push(false);
        assert!(route(&a, &w, &Flat(150_000)).is_ok());
    }

    #[test]
    fn steps_compare() {
        let a = Step::Through {
            at: P::new(1, 2),
            posture: None,
        };
        assert_eq!(a.clone(), a);
    }

    #[test]
    fn a_route_with_a_via_makes_two_runs_and_one_via() {
        let a = ask(
            false,
            vec![Step::Via {
                at: P::new(5_000_000, 0),
                near: false,
                layer: 3,
                span: None,
            }],
            P::new(10_000_000, 5_000_000),
        );
        let r = route(&a, &Pads(vec![]), &Flat(150_000)).unwrap();
        assert_eq!(r.runs.len(), 2);
        assert_eq!((r.runs[0].layer, r.runs[1].layer), (0, 3));
        assert_eq!(r.vias, [(P::new(5_000_000, 0), 0, 3)]);
        assert_eq!(
            r.runs[1].edges.last().unwrap().end(),
            P::new(10_000_000, 5_000_000)
        );
        assert_eq!(r.runs[0].edges.first().unwrap().start(), P::new(0, 0));
    }

    #[test]
    fn a_via_steps_span_is_the_one_given() {
        let a = ask(
            false,
            vec![Step::Via {
                at: P::new(5_000_000, 0),
                near: false,
                layer: 2,
                span: Some((0, 3)),
            }],
            P::new(10_000_000, 5_000_000),
        );
        let r = route(&a, &Pads(vec![]), &Flat(150_000)).unwrap();
        assert_eq!((r.runs[0].layer, r.runs[1].layer), (0, 2));
        assert_eq!(r.vias, [(P::new(5_000_000, 0), 0, 3)]);
    }

    #[test]
    fn shove_mode_pushes_what_walkaround_cant_pass() {
        // Another net's track runs past both ends of the route, 0.3 mm
        // off: walkaround can't go round it, shove pushes it up.
        let w = Tracks(vec![flat_track(1, 2, 300_000)], vec![]);
        let mut a = ask(false, vec![], P::new(9_000_000, 0));
        a.from = P::new(1_000_000, 0);
        a.mode = Mode::Walkaround;
        assert!(
            matches!(
                route(&a, &w, &Flat(150_000)),
                Err(Refusal::Blocked { by: 1, .. })
            ),
            "{:?}",
            route(&a, &w, &Flat(150_000))
        );
        a.mode = Mode::Shove;
        let shoved = route(&a, &w, &Flat(150_000)).unwrap();
        assert_eq!(
            shoved.runs[0].edges.len(),
            1,
            "straight through: {:?}",
            shoved.runs[0].edges
        );
        assert_eq!(shoved.shoved.len(), 1);
        let (_, now) = &shoved.shoved[0];
        let Movable::Track { pts, .. } = now else {
            unreachable!()
        };
        assert!(pts.iter().all(|p| p.y >= 300_000), "pushed up: {pts:?}");
    }

    #[test]
    fn a_cut_is_refused_only_where_it_crosses_a_movable_centreline() {
        // Shove mode: a right angle (0,0)-(10,0)-(10,10) mm smoothed. Net
        // 2's movable V overlaps the 45° chord with its apex copper, but
        // its centreline never meets it: the chord is laid (and the V
        // shoved after), as before ryueda 24.A.
        let v = |pts: Vec<P>| Movable::Track {
            key: 1,
            net: 2,
            layer: 0,
            pts,
            width: 200_000,
            radius: 0,
        };
        let corner = || {
            vec![Leg {
                layer: 0,
                pts: vec![
                    P::new(0, 0),
                    P::new(10_000_000, 0),
                    P::new(10_000_000, 10_000_000),
                ],
                keep: vec![],
            }]
        };
        let mut a = ask(false, vec![], P::new(10_000_000, 10_000_000));
        a.mode = Mode::Shove;
        let smoothed = |a: &Ask, w: &Tracks| {
            runs(a, corner(), &FixedOnly(w), w, &Flat(150_000)).unwrap()[0]
                .pts
                .clone()
        };
        let overlapping = Tracks(
            vec![v(vec![
                P::new(7_000_000, 3_000_000),
                P::new(5_200_000, 5_000_000),
                P::new(9_000_000, 7_000_000),
            ])],
            vec![],
        );
        assert_eq!(
            smoothed(&a, &overlapping),
            [P::new(0, 0), P::new(10_000_000, 10_000_000)],
            "the chord"
        );
        // A track whose centreline crosses the chord: the cut would end
        // in `Crosses`, so the corner is kept.
        let crossing = Tracks(
            vec![v(vec![
                P::new(3_000_000, 7_000_000),
                P::new(7_000_000, 3_000_000),
            ])],
            vec![],
        );
        assert_eq!(smoothed(&a, &crossing).len(), 3, "the corner");
        // Corners of 90 keep the right angle whatever stands by it, where
        // main cut it at 45° (ryueda 27.D, #2002).
        a.corners = Corners::Deg90;
        for w in [&overlapping, &crossing] {
            let r = route(&a, w, &Flat(150_000)).unwrap();
            assert_eq!(r.runs[0].pts.len(), 3, "the corner: {:?}", r.runs[0].pts);
            assert!(r.shoved.is_empty());
        }
    }

    /// ryueda 27.D (#1999): a 1 mm disc keeps a 0.15 mm track 0.2 mm off
    /// it and no farther, along the axes and at 45°, at either end: laid
    /// from 1 µm more than it needs, refused from 1 µm less, saying what
    /// it needs and has. The octagon round its box refused 0.4 mm at 45°.
    #[test]
    fn a_disc_is_kept_off_by_its_circle_all_round() {
        let disc = Item {
            body: Body::stroke(P::new(0, 0), P::new(0, 0), 1_000_000),
            ..pad(1, 0, 0)
        };
        let w = Pads(vec![disc]);
        for (dx, dy) in [
            (1, 0),
            (0, 1),
            (-1, 0),
            (1, 1),
            (-1, 1),
            (1, -1),
            (12, 5),
            (5, -12),
        ] {
            let l = ryu_math::sqrt((dx * dx + dy * dy) as f64);
            // The end's centre: the disc's radius, half the track, the gap.
            let at = |gap: i64, side: i64| {
                let r = (500_000 + 75_000 + gap) as f64 * side as f64 / l;
                P::new(
                    (dx as f64 * r).round() as i64,
                    (dy as f64 * r).round() as i64,
                )
            };
            for near_end in [false, true] {
                let go = |gap: i64| {
                    let mut a = ask(false, vec![], at(3_000_000, -1));
                    a.from = at(gap, 1);
                    a.width = vec![150_000; 4];
                    a.detour_factor = 6;
                    a.sides = vec![true];
                    if near_end {
                        std::mem::swap(&mut a.from, &mut a.to);
                    }
                    (route(&a, &w, &Flat(200_000)), a)
                };
                let (r, a) = go(201_000);
                let run = &r
                    .unwrap_or_else(|e| panic!("({dx},{dy}) {near_end}: {e:?}"))
                    .runs[0];
                assert_eq!((run.pts[0], *run.pts.last().unwrap()), (a.from, a.to));
                assert!(edges_clear(&run.edges, 0, 1, 150_000, &w, &Flat(200_000)));
                let straight = crate::leg::octilinear(a.from, a.to);
                assert!(
                    !straight
                        || run
                            .pts
                            .windows(2)
                            .all(|s| crate::leg::octilinear(s[0], s[1])),
                    "{:?}",
                    run.pts
                );
                let (r, _) = go(199_000);
                let Err(Refusal::Blocked {
                    by: 1,
                    beside: Some(b),
                    ..
                }) = r
                else {
                    panic!("({dx},{dy}) {near_end}: {r:?}");
                };
                assert_eq!((b.need_nm, b.width_nm, b.layer), (200_000, 150_000, 0));
                assert!((b.had_nm - 199_000).abs() <= 1, "{b:?}");
            }
        }
    }

    #[test]
    fn strict_refuses_what_walkaround_goes_round() {
        let w = Pads(vec![pad(1, 5_000_000, 300_000)]);
        let a = ask(true, vec![], P::new(10_000_000, 0));
        assert!(matches!(
            route(&a, &w, &Flat(150_000)),
            Err(Refusal::Blocked { by: 1, .. })
        ));
        let a = ask(false, vec![], P::new(10_000_000, 0));
        let r = route(&a, &w, &Flat(150_000)).unwrap();
        assert!(edges_clear(
            &r.runs[0].edges,
            0,
            1,
            200_000,
            &w,
            &Flat(150_000)
        ));
    }

    #[test]
    fn arc_corners_are_kept_only_where_clear() {
        let mut a = ask(
            false,
            vec![Step::Through {
                at: P::new(5_000_000, 0),
                posture: None,
            }],
            P::new(5_000_000, 5_000_000),
        );
        a.corners = Corners::Arc;
        a.radius = 1_000_000;
        let r = route(&a, &Pads(vec![]), &Flat(150_000)).unwrap();
        assert!(
            r.runs[0].edges.iter().any(|e| matches!(e, Edge::Arc(_))),
            "{:?}",
            r.runs[0].edges
        );
    }
}
