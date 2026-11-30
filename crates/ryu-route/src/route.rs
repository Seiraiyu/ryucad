//! One route (design 1036): legs between the caller's points, layer by
//! layer, vias where asked, fixed obstacles walked round (or refused in
//! strict mode), smoothed, cornered. The caller resolves anchors to
//! points and judges the result with its own DRC.

use ryu_board::geom::{Edge, Nm, Point};
use ryu_copper::measure::{self, Body, Verdict};

use crate::leg::{Corners, Posture, leg};
use crate::walk::{Refusal, collisions, seg_len, walk};
use crate::world::{Clearances, Obstacles};

#[derive(Clone, Debug)]
pub enum Step {
    /// A waypoint, with its own posture for the leg into it.
    Through { at: Point, posture: Option<Posture> },
    /// A via at `at` (or placed near it by the legaliser when `near`);
    /// the route goes on on `layer`.
    Via { at: Point, near: bool, layer: usize },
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
    /// Any obstacle at all refuses; nothing is walked round.
    pub strict: bool,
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
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Routed {
    pub runs: Vec<Run>,
    /// Each via: where, and its span's first and last layers.
    pub vias: Vec<(Point, usize, usize)>,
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
) -> Result<Routed, Refusal<K>> {
    let width = |l: usize| ask.width.get(l).copied().unwrap_or(ask.width[0]);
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
            Step::Via { at, near, layer } => {
                let span: Vec<usize> = (cur.layer.min(*layer)..=cur.layer.max(*layer)).collect();
                let p = if *near {
                    crate::via::place_via(
                        *at,
                        ask.grid,
                        ask.via_search,
                        ask.via_diameter,
                        &span,
                        ask.net,
                        obstacles,
                        clearances,
                    )?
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

    let mut runs = Vec::new();
    for r in runs_pts {
        let w = width(r.layer);
        let pts = if ask.strict {
            for s in r.pts.windows(2) {
                if let Some((it, _)) =
                    collisions(s[0], s[1], r.layer, ask.net, w, obstacles, clearances)
                        .into_iter()
                        .min_by(|a, b| a.0.key.cmp(&b.0.key))
                {
                    return Err(Refusal::Blocked { by: it.key });
                }
            }
            r.pts.clone()
        } else {
            let straight: f64 = r.pts.windows(2).map(|s| seg_len(s[0], s[1])).sum();
            let cap = (straight * ask.detour_factor.max(1) as f64) as Nm + 1;
            walk(&r.pts, r.layer, ask.net, w, obstacles, clearances, cap)?
        };
        // Waypoints keep their places: find them again in the walked path.
        let kept: Vec<usize> = pts
            .iter()
            .enumerate()
            .filter(|(_, p)| r.keep.iter().any(|&k| r.pts[k] == **p))
            .map(|(i, _)| i)
            .collect();
        let clear = |window: &[Point]| {
            window.windows(2).all(|s| {
                collisions(s[0], s[1], r.layer, ask.net, w, obstacles, clearances).is_empty()
            })
        };
        let pts = crate::smooth::smooth(&pts, &kept, clear);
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
        });
    }
    Ok(Routed { runs, vias })
}

/// Whether every edge (arcs judged as their exact strokes) clears the
/// other nets.
fn edges_clear<K: Clone>(
    edges: &[Edge],
    layer: usize,
    net: u32,
    w: Nm,
    obstacles: &impl Obstacles<K>,
    clearances: &impl Clearances<K>,
) -> bool {
    edges.iter().all(|e| {
        let shape = ryu_board::shape::Shape {
            parts: vec![ryu_board::shape::Part {
                polarity: ryu_board::model::Polarity::Positive,
                piece: ryu_board::shape::Piece::Stroke(ryu_board::geom::Stroke {
                    path: vec![*e],
                    pen: ryu_board::geom::Pen::Round(w),
                }),
            }],
            ..ryu_board::shape::Shape::default()
        };
        let body = Body::of_shape(&shape, &Default::default());
        obstacles
            .near(layer, &body, clearances.reach())
            .into_iter()
            .filter(|i| i.net != Some(net))
            .filter(|i| i.blocks.stops(crate::world::Placing::Track))
            .all(|i| {
                measure::closer(&body, &i.body, clearances.need(net, &i, layer)) == Verdict::No
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Flat, Pads, pad};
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
            detour_factor: 3,
            strict,
        }
    }

    #[test]
    fn a_route_with_a_via_makes_two_runs_and_one_via() {
        let a = ask(
            false,
            vec![Step::Via {
                at: P::new(5_000_000, 0),
                near: false,
                layer: 3,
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
    fn strict_refuses_what_walkaround_goes_round() {
        let w = Pads(vec![pad(1, 5_000_000, 300_000)]);
        let a = ask(true, vec![], P::new(10_000_000, 0));
        assert!(matches!(
            route(&a, &w, &Flat(150_000)),
            Err(Refusal::Blocked { by: 1 })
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
