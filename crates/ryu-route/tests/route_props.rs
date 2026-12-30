//! On seeded worlds of pads, every route either refuses or is clear of
//! every other-net item by its clearance, exactly; and the same on one
//! thread and eight (design 1036).

use ryu_board::geom::{Edge, Pen, Point as P, Stroke};
use ryu_board::model::Polarity;
use ryu_board::shape::{Part, Piece, Shape};
use ryu_copper::measure::{self, Body, Verdict};
use ryu_route::leg::{Corners, Posture, leg};
use ryu_route::route::{Ask, Mode, Step, route};
use ryu_route::shove::Caps;
use ryu_route::world::*;

fn rng(seed: u64) -> impl FnMut() -> u64 {
    let mut s = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    move || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s
    }
}

struct W(Vec<Item<u32>>);

impl Obstacles<u32> for W {
    fn near(&self, l: usize, b: &Body, d: i64) -> Vec<Item<u32>> {
        self.0
            .iter()
            .filter(|i| i.layer == l && measure::within(b, &i.body, d) != Verdict::No)
            .cloned()
            .collect()
    }
}

struct F;

impl Clearances<u32> for F {
    fn need(&self, _: u32, _: &Item<u32>, _: usize) -> i64 {
        150_000
    }
    fn reach(&self) -> i64 {
        150_000
    }
}

fn world(seed: u64) -> W {
    let mut r = rng(seed);
    W((0..12)
        .map(|k| {
            let x = (r() % 18_000_000) as i64 + 1_000_000;
            let y = (r() % 8_000_000) as i64 - 4_000_000;
            Item {
                key: k,
                net: Some(9),
                layer: 0,
                fixed: true,
                blocks: Blocks::All,
                body: Body::stroke(P::new(x - 300_000, y), P::new(x + 300_000, y), 600_000),
            }
        })
        .collect())
}

fn body(edges: &[Edge], w: i64) -> Body {
    let shape = Shape {
        parts: vec![Part {
            polarity: Polarity::Positive,
            piece: Piece::Stroke(Stroke {
                path: edges.to_vec(),
                pen: Pen::Round(w),
            }),
        }],
        ..Shape::default()
    };
    Body::of_shape(&shape, &Default::default())
}

fn run(seed: u64) -> String {
    let w = world(seed);
    let mut r = rng(seed ^ 0xABCD);
    let steps = if seed.is_multiple_of(3) {
        vec![Step::Through {
            at: P::new(10_000_000, (r() % 6_000_000) as i64 - 3_000_000),
            posture: None,
        }]
    } else {
        vec![]
    };
    let ask = Ask {
        net: 1,
        from: P::new(0, 0),
        to: P::new(20_000_000, 0),
        layer: 0,
        steps,
        corners: if seed.is_multiple_of(2) {
            Corners::Deg45
        } else {
            Corners::Arc
        },
        posture: if seed % 4 < 2 {
            Posture::Straight
        } else {
            Posture::Diagonal
        },
        radius: 500_000,
        width: vec![200_000],
        via_diameter: 600_000,
        grid: 50_000,
        via_search: 2_000_000,
        sides: Vec::new(),
        via_prefer: None,
        detour_factor: 4,
        mode: Mode::Walkaround,
        caps: Caps::DEFAULT,
    };
    match route(&ask, &w, &F) {
        Err(e) => format!("{e:?}"),
        Ok(r) => {
            for run in &r.runs {
                let b = body(&run.edges, run.width);
                for it in &w.0 {
                    assert_eq!(
                        measure::closer(&b, &it.body, 150_000),
                        Verdict::No,
                        "seed {seed} item {}",
                        it.key
                    );
                }
                assert_eq!(run.edges.first().unwrap().start(), P::new(0, 0));
                assert_eq!(run.edges.last().unwrap().end(), P::new(20_000_000, 0));
            }
            format!("{r:?}")
        }
    }
}

#[test]
fn routes_are_clear_or_refused_and_alike_on_any_thread_count() {
    let pool = |n| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build()
            .unwrap()
    };
    let one: Vec<String> = pool(1).install(|| (0..64).map(run).collect());
    let eight: Vec<String> = pool(8).install(|| (0..64).map(run).collect());
    assert_eq!(one, eight);
    let routed = one.iter().filter(|s| s.starts_with("Routed")).count();
    assert!(routed >= 32, "only {routed} of 64 routed");
}

/// ryueda 27.D (#2002): a route of 90° corners runs along the axes and
/// turns at right angles alone, in every mode, and stays clear.
#[test]
fn right_angle_routes_hold_only_right_angles() {
    let mut laid = 0;
    for seed in 0..64u64 {
        let w = world(seed);
        let mut r = rng(seed ^ 0x90);
        let mut at = |x: i64| P::new(x, (r() % 8_000_000) as i64 - 4_000_000);
        for mode in [Mode::Walkaround, Mode::Shove, Mode::Strict] {
            let ask = Ask {
                net: 1,
                from: at(0),
                to: at(20_000_000),
                layer: 0,
                steps: vec![],
                corners: Corners::Deg90,
                posture: [Posture::Straight, Posture::Diagonal][seed as usize % 2],
                radius: 0,
                width: vec![200_000],
                via_diameter: 600_000,
                grid: 50_000,
                via_search: 2_000_000,
                sides: vec![true; 8],
                via_prefer: None,
                detour_factor: 4,
                mode,
                caps: Caps::DEFAULT,
            };
            let Ok(got) = route(&ask, &w, &F) else {
                continue;
            };
            laid += 1;
            let run = &got.runs[0];
            assert_eq!((run.pts[0], *run.pts.last().unwrap()), (ask.from, ask.to));
            for s in run.pts.windows(2) {
                let axis = s[0].x == s[1].x || s[0].y == s[1].y;
                assert!(axis, "seed {seed} {mode:?}: {:?}", run.pts);
            }
            let straight_on = |s: &[P]| {
                let (u, v) = (s[1].minus(s[0]), s[2].minus(s[1]));
                u.0 * v.0 + u.1 * v.1 != 0
            };
            assert!(
                !run.pts.windows(3).any(straight_on),
                "seed {seed}: {:?}",
                run.pts
            );
            let b = body(&run.edges, run.width);
            for it in &w.0 {
                let v = measure::closer(&b, &it.body, 150_000);
                assert_eq!(v, Verdict::No, "seed {seed} {mode:?} item {}", it.key);
            }
        }
    }
    assert!(laid >= 96, "only {laid} of 192 laid");
}

/// ryueda 27.D (#1999): on seeded discs and ends, an end that has its
/// clearance of the one disc in the way is never refused, and what is
/// laid clears every disc.
#[test]
fn a_disc_never_refuses_an_end_that_clears_it() {
    let mut laid = 0;
    for seed in 0..2_000u64 {
        let mut r = rng(seed ^ 0xD15C);
        let mut n = |k: i64| (r() % k as u64) as i64;
        let (d, w, need) = (
            300_000 + n(1_500_000),
            100_000 + n(200_000),
            100_000 + n(200_000),
        );
        let disc = Item {
            key: 0,
            net: Some(9),
            layer: 0,
            fixed: true,
            blocks: Blocks::All,
            body: Body::stroke(P::new(0, 0), P::new(0, 0), d),
        };
        let reach = (d + w) / 2 + need;
        // An end within 10 % of the reach past it, and one farther off.
        let from = P::new(n(2 * reach) - reach, n(2 * reach) - reach);
        let to = P::new(-from.x * 3 + n(1_000_000), -from.y * 3 + n(1_000_000));
        let clear = |p: P| measure::closer(&Body::stroke(p, p, w), &disc.body, need) == Verdict::No;
        if !clear(from) || !clear(to) {
            continue;
        }
        struct One(i64);
        impl Clearances<u32> for One {
            fn need(&self, _: u32, _: &Item<u32>, _: usize) -> i64 {
                self.0
            }
            fn reach(&self) -> i64 {
                self.0
            }
        }
        for corners in [Corners::Deg45, Corners::Deg90] {
            let ask = Ask {
                net: 1,
                from,
                to,
                layer: 0,
                steps: vec![],
                corners,
                posture: Posture::Straight,
                radius: 0,
                width: vec![w],
                via_diameter: 600_000,
                grid: 50_000,
                via_search: 2_000_000,
                sides: vec![true; 4],
                via_prefer: None,
                detour_factor: 8,
                mode: Mode::Walkaround,
                caps: Caps::DEFAULT,
            };
            // A leg's own corner on the disc is no end of the caller's; and
            // at 45° one beside it, within the octagon round it, is the
            // search's to route (`walk`: it would thread a row of pads).
            let pts = leg(from, to, ask.posture, corners);
            let beside = |p: &P| ryu_math::hypot(p.x as f64, p.y as f64) < 1.09 * reach as f64;
            if !pts.iter().copied().all(clear)
                || corners == Corners::Deg45 && pts[1..pts.len() - 1].iter().any(beside)
            {
                continue;
            }
            laid += 1;
            let world = W(vec![disc.clone()]);
            let got = route(&ask, &world, &One(need))
                .unwrap_or_else(|e| panic!("seed {seed} {corners:?} {from:?} {to:?}: {e:?}"));
            let b = body(&got.runs[0].edges, w);
            let v = measure::closer(&b, &disc.body, need);
            assert_eq!(
                v,
                Verdict::No,
                "seed {seed} {corners:?}: {:?}",
                got.runs[0].pts
            );
        }
    }
    assert!(laid >= 100, "only {laid} ends near a disc");
}
