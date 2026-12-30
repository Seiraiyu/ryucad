//! On seeded worlds of pads, every route either refuses or is clear of
//! every other-net item by its clearance, exactly; and the same on one
//! thread and eight (design 1036).

use ryu_board::geom::{Edge, Pen, Point as P, Stroke};
use ryu_board::model::Polarity;
use ryu_board::shape::{Part, Piece, Shape};
use ryu_copper::measure::{self, Body, Verdict};
use ryu_route::leg::{Corners, Posture};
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
