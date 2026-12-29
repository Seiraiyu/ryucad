//! On seeded worlds of movable tracks and vias (nets 2 to 9) and fixed
//! pads (net 20), a route in shove mode either refuses, or leaves the new
//! copper and every moved item clear of every other-net item by its
//! clearance, exactly; no fixed item moved; every shoved track kept its
//! net, layer, width and ends (but an end on a via that moved); and one
//! thread and eight give the same answer (design 1036).

use std::collections::BTreeMap;

use ryu_board::geom::{Nm, Point as P};
use ryu_copper::measure::{self, Body, Verdict};
use ryu_route::leg::{Corners, Posture};
use ryu_route::route::{Ask, Mode, route};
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

struct W {
    movable: Vec<Movable<u32>>,
    pads: Vec<Item<u32>>,
}

impl Obstacles<u32> for W {
    fn near(&self, l: usize, b: &Body, d: Nm) -> Vec<Item<u32>> {
        let mut out: Vec<Item<u32>> = self.movable.iter().flat_map(|m| self.items_of(m)).collect();
        out.extend(self.pads.iter().cloned());
        out.retain(|i| i.layer == l && measure::within(b, &i.body, d) != Verdict::No);
        out.sort_by_key(|i| i.key);
        out
    }
    fn movable(&self, key: &u32) -> Option<Movable<u32>> {
        self.movable.iter().find(|m| m.key() == key).cloned()
    }
    fn attached(&self, net: u32, at: P, span: (usize, usize)) -> Vec<Movable<u32>> {
        self.movable
            .iter()
            .filter(|m| matches!(m, Movable::Track { net: n, layer, .. } if *n == net && (span.0..=span.1).contains(layer)))
            .filter(|m| m.ends().contains(&at))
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

/// Horizontal tracks of nets 2.. across the board at seeded heights,
/// some ending on a via; pads of net 20 near the ends.
fn world(seed: u64) -> W {
    let mut r = rng(seed);
    let mut movable = Vec::new();
    let mut key = 1;
    for k in 0..6 {
        let y = (r() % 6_000_000) as i64 - 3_000_000;
        let x0 = (r() % 2_000_000) as i64;
        let x1 = 18_000_000 + (r() % 2_000_000) as i64;
        let net = 2 + k as u32;
        movable.push(Movable::Track {
            key,
            net,
            layer: 0,
            pts: vec![P::new(x0, y), P::new(x1, y)],
            width: 200_000,
            radius: 0,
        });
        key += 1;
        if r().is_multiple_of(3) {
            movable.push(Movable::Via {
                key,
                net,
                at: P::new(x1, y),
                diameter: 600_000,
                drill: 300_000,
                span: (0, 1),
                diameters: Vec::new(),
            });
            key += 1;
        }
    }
    let pads = (0..3)
        .map(|k| {
            let x = (r() % 16_000_000) as i64 + 2_000_000;
            let y = if r().is_multiple_of(2) {
                4_500_000
            } else {
                -4_500_000
            };
            Item {
                key: 100 + k,
                net: Some(20),
                layer: 0,
                fixed: true,
                blocks: Blocks::All,
                body: Body::stroke(P::new(x - 300_000, y), P::new(x + 300_000, y), 600_000),
            }
        })
        .collect();
    W { movable, pads }
}

fn run(seed: u64) -> String {
    let w = world(seed);
    let mut r = rng(seed ^ 0x5157);
    let y = (r() % 4_000_000) as i64 - 2_000_000;
    let ask = Ask {
        net: 1,
        from: P::new(1_000_000, y),
        to: P::new(19_000_000, y + (r() % 2_000_000) as i64 - 1_000_000),
        layer: 0,
        steps: vec![],
        corners: if seed.is_multiple_of(2) {
            Corners::Deg45
        } else {
            Corners::Arc
        },
        posture: Posture::Straight,
        radius: 500_000,
        width: vec![200_000; 2],
        via_diameter: 600_000,
        grid: 50_000,
        via_search: 2_000_000,
        sides: Vec::new(),
        via_prefer: None,
        detour_factor: 4,
        mode: Mode::Shove,
        caps: Caps::DEFAULT,
    };
    match route(&ask, &w, &F) {
        Err(e) => format!("{e:?}"),
        Ok(got) => {
            let mut now: BTreeMap<u32, Movable<u32>> =
                w.movable.iter().map(|m| (*m.key(), m.clone())).collect();
            for (was, after) in &got.shoved {
                match (was, after) {
                    (
                        Movable::Track {
                            net: a,
                            layer: la,
                            width: wa,
                            pts: pa,
                            ..
                        },
                        Movable::Track {
                            net: b,
                            layer: lb,
                            width: wb,
                            pts: pb,
                            ..
                        },
                    ) => {
                        assert_eq!(
                            (a, la, wa),
                            (b, lb, wb),
                            "seed {seed}: a shoved track keeps its net, layer and width"
                        );
                        let vias: Vec<P> = got
                            .shoved
                            .iter()
                            .filter_map(|(v, _)| match v {
                                Movable::Via { at, .. } => Some(*at),
                                _ => None,
                            })
                            .collect();
                        for (e0, e1) in [(pa[0], pb[0]), (*pa.last().unwrap(), *pb.last().unwrap())]
                        {
                            assert!(
                                e0 == e1 || vias.contains(&e0),
                                "seed {seed}: an end moved without its via"
                            );
                        }
                    }
                    (Movable::Via { .. }, Movable::Via { .. }) => {}
                    _ => panic!("seed {seed}: an object changed kind"),
                }
                now.insert(*after.key(), after.clone());
            }
            // The new copper and everything moved clear of every other
            // net, exactly (the seeded world's own near misses between
            // items nothing touched aren't the shove's).
            let moved: Vec<u32> = got.shoved.iter().map(|(_, n)| *n.key()).collect();
            let mut bodies: Vec<(u32, usize, Body, bool)> = Vec::new();
            for run in &got.runs {
                bodies.push((1, run.layer, stroke_body(&run.edges, run.width), true));
            }
            for m in now.values() {
                for l in 0..2 {
                    if let Some(b) = m.body(l) {
                        bodies.push((m.net(), l, b, moved.contains(m.key())));
                    }
                }
            }
            for p in &w.pads {
                bodies.push((20, p.layer, p.body.clone(), false));
            }
            for i in 0..bodies.len() {
                for j in i + 1..bodies.len() {
                    let ((ni, li, bi, fi), (nj, lj, bj, fj)) = (&bodies[i], &bodies[j]);
                    if ni != nj && li == lj && (*fi || *fj) {
                        assert_eq!(
                            measure::closer(bi, bj, 150_000),
                            Verdict::No,
                            "seed {seed}: {ni} and {nj} too near"
                        );
                    }
                }
            }
            format!("{got:?}")
        }
    }
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryu-route --release --test shove_props"
)]
fn shoves_are_clear_or_refused_and_alike_on_any_thread_count() {
    let pool = |n| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build()
            .unwrap()
    };
    let (mut ok, mut refused) = (0, 0);
    for seed in 0..64 {
        let one = pool(1).install(|| run(seed));
        let eight = pool(8).install(|| run(seed));
        assert_eq!(one, eight, "seed {seed}");
        if one.starts_with("Routed") {
            ok += 1
        } else {
            refused += 1;
        }
    }
    println!("64 worlds: {ok} routed with shoves, {refused} refused");
    assert!(ok >= 16, "too few shoves succeed to mean anything: {ok}");
}
