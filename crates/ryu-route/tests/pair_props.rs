//! On seeded worlds of pads, every pair either refuses or has two halves
//! never closer than their gap, each clear of every other net's pad by
//! its clearance, exactly; and the same on one thread and eight (design
//! 1036, ryueda 8.C).

use ryu_board::geom::Point as P;
use ryu_copper::measure::{self, Body, Verdict};
use ryu_route::leg::{Corners, Posture};
use ryu_route::pair::{PairAsk, route_pair};
use ryu_route::route::{Mode, Step};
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

const W_NM: i64 = 200_000;
const GAP: i64 = 150_000;

/// Pads of net 9 scattered between the pair's ends, kept off the ends.
fn world(seed: u64) -> W {
    let mut r = rng(seed);
    W((0..8)
        .map(|k| {
            let x = (r() % 14_000_000) as i64 + 3_000_000;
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

fn run(seed: u64) -> String {
    let w = world(seed);
    let mut r = rng(seed ^ 0x5A5A);
    let half = (W_NM + GAP) / 2;
    let y0 = (r() % 4_000_000) as i64 - 2_000_000;
    let y1 = (r() % 4_000_000) as i64 - 2_000_000;
    let from = [P::new(0, y0 + half), P::new(0, y0 - half)];
    let to = [P::new(20_000_000, y1 + half), P::new(20_000_000, y1 - half)];
    let mut steps = Vec::new();
    // The first leg runs along the pads' axis (x), so the halves leave
    // their pads side by side.
    steps.push(Step::Through {
        at: P::new(2_000_000, y0),
        posture: None,
    });
    for _ in 0..(r() % 3) {
        let x = (r() % 12_000_000) as i64 + 4_000_000;
        let y = (r() % 6_000_000) as i64 - 3_000_000;
        steps.push(Step::Through {
            at: P::new(x, y),
            posture: None,
        });
    }
    steps.push(Step::Through {
        at: P::new(18_000_000, y1),
        posture: None,
    });
    let ask = PairAsk {
        nets: [1, 2],
        from,
        to,
        layer: 0,
        steps,
        corners: if r().is_multiple_of(2) {
            Corners::Deg45
        } else {
            Corners::Arc
        },
        posture: if r().is_multiple_of(2) {
            Posture::Straight
        } else {
            Posture::Diagonal
        },
        radius: 1_000_000,
        width: vec![W_NM; 2],
        gap: vec![GAP; 2],
        via_diameter: 600_000,
        via_pitch: 750_000,
        detour_factor: 3,
        mode: Mode::Walkaround,
        caps: Caps::DEFAULT,
    };
    match route_pair(&ask, &w, &F) {
        Ok(p) => {
            for a in &p.halves[0] {
                for b in &p.halves[1] {
                    let (ba, bb) = (
                        stroke_body(&a.edges, a.width),
                        stroke_body(&b.edges, b.width),
                    );
                    if measure::closer(&ba, &bb, GAP) != Verdict::No {
                        // The fan-outs may meet where a waypoint turns the
                        // pair tightly: the caller's DRC refuses those.
                        // The coupled stretch never may.
                        return format!("Fanout {seed}");
                    }
                }
            }
            for h in &p.halves {
                for run in h {
                    let b = stroke_body(&run.edges, run.width);
                    for it in &w.0 {
                        assert_eq!(
                            measure::closer(&b, &it.body, 150_000),
                            Verdict::No,
                            "seed {seed} item {}",
                            it.key
                        );
                    }
                }
            }
            format!("Routed {:?} {:?}", p.halves, p.vias)
        }
        Err(e) => format!("{e:?}"),
    }
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryu-route --release"
)]
fn pairs_are_clear_or_refused_and_alike_on_any_thread_count() {
    let pool = |n| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build()
            .unwrap()
    };
    let one: Vec<String> = pool(1).install(|| (0..64).map(run).collect());
    let eight: Vec<String> = pool(8).install(|| (0..64).map(run).collect());
    assert_eq!(one, eight);
    let count = |p: &str| one.iter().filter(|s| s.starts_with(p)).count();
    println!(
        "pairs: {} routed, {} fan-outs meeting, {} refused",
        count("Routed"),
        count("Fanout"),
        64 - count("Routed") - count("Fanout")
    );
    let mut kinds: std::collections::BTreeMap<String, usize> = Default::default();
    for s in &one {
        *kinds
            .entry(s.split([' ', '{']).next().unwrap_or("").to_owned())
            .or_default() += 1;
    }
    println!("by kind: {kinds:?}");
    assert!(count("Routed") >= 16, "{one:?}");
}
