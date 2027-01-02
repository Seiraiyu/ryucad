//! The DC solve (ryueda 12.E) against series resistance: seeded rails of
//! tracks on random layers joined by vias, from a source to a load, drop
//! exactly their current times their series resistance; random sheets of
//! copper laid over them in parallel only ever lower the drop, never
//! below zero; and one thread solves as eight do. Debug builds run a
//! tenth of the cases.

use ryu_board::geom::Point;
use ryu_board::model::Polarity;
use ryu_board::testing::Lcg;
use ryu_copper::pi::{Barrel, Problem, Sheet, Strip, Tap, solve};
use ryu_copper::poly::{Rings, merge_layer};

const CASES: u64 = if cfg!(debug_assertions) { 4 } else { 40 };
const MM: i64 = 1_000_000;
/// 35 µm of copper at 1.72e-8 Ω·m: the conductance per square.
const G: f64 = 35e-6 / 1.72e-8;

/// A seeded rail: its problem (no sheets yet), its series resistance and
/// its load's current.
fn rail(seed: u64) -> (Problem, f64, f64) {
    let mut g = Lcg::new(seed);
    let mut p = Problem {
        sheets: Vec::new(),
        strips: Vec::new(),
        barrels: Vec::new(),
        sources: Vec::new(),
        loads: Vec::new(),
        cell_nm: 100_000,
        reach_nm: 200_000,
        max_nodes: 1_000_000,
    };
    let mut at = Point::new(0, 0);
    let mut layer = 0usize;
    let mut r = 0.0;
    p.sources.push((Tap { at, layer }, 3.3));
    for k in 0..g.range(1, 6) {
        // Perhaps a via to another layer (through the layers between,
        // which hold none of the rail's copper), then a track of up to
        // three segments.
        if k > 0 && g.coin() {
            let to = (layer + g.range(1, 3) as usize) % 4;
            let (lo, hi) = (layer.min(to), layer.max(to));
            let span_g = g.range(1_000, 100_000) as f64;
            r += (hi - lo) as f64 / span_g;
            p.barrels.push(Barrel {
                at,
                land_nm: 0,
                layers: (lo..=hi).collect(),
                g: vec![span_g; hi - lo],
            });
            layer = to;
        }
        let mut path = vec![at];
        let mut len = 0.0;
        for _ in 0..g.range(1, 4) {
            let next = if g.coin() {
                Point::new(at.x + g.range(MM, 8 * MM), at.y)
            } else {
                Point::new(at.x, at.y + g.range(MM, 8 * MM))
            };
            len += ((next.x - at.x) + (next.y - at.y)) as f64;
            at = next;
            path.push(at);
        }
        let w = g.range(100_000, 2 * MM);
        r += len / (G * w as f64);
        p.strips.push(Strip {
            layer,
            path,
            width_nm: w,
            g_square: G,
        });
    }
    let amps = g.range(1, 50) as f64 / 10.0;
    p.loads.push((Tap { at, layer }, amps));
    (p, r, amps)
}

fn rect(x0: i64, y0: i64, x1: i64, y1: i64) -> ryu_copper::poly::Polygons {
    let r = Rings {
        rings: vec![vec![
            Point::new(x0, y0),
            Point::new(x1, y0),
            Point::new(x1, y1),
            Point::new(x0, y1),
        ]],
        bound: 0,
    };
    merge_layer(&[(Polarity::Positive, r)], &[])
}

#[test]
fn seeded_rails_drop_their_series_resistance_times_their_current() {
    for seed in 0..CASES {
        let (p, r, amps) = rail(seed);
        let s = solve(&p).unwrap();
        let drop = 3.3 - s.loads[0].unwrap();
        assert!(
            (drop - amps * r).abs() <= 1e-9 * (amps * r).max(1e-6),
            "seed {seed}: {drop} against {}",
            amps * r
        );
        // Every strip and barrel of a series rail carries the whole load.
        for c in s.strips.iter().chain(&s.barrels) {
            assert!((c - amps).abs() < 1e-6 * amps, "seed {seed}: {c} of {amps}");
        }
    }
}

#[test]
fn sheets_in_parallel_only_lower_the_drop() {
    for seed in 0..CASES {
        let (mut p, r, amps) = rail(seed);
        let mut g = Lcg::new(seed ^ 0x5eed);
        for _ in 0..g.range(1, 4) {
            let (x, y) = (g.range(-2 * MM, 20 * MM), g.range(-2 * MM, 20 * MM));
            let layer = g.range(0, 4) as usize;
            p.sheets.push(Sheet {
                layer,
                copper: rect(x, y, x + g.range(MM, 10 * MM), y + g.range(MM, 10 * MM)),
                g_square: G,
                origin: None,
            });
        }
        let s = solve(&p).unwrap();
        let drop = 3.3 - s.loads[0].unwrap();
        assert!(
            drop >= -1e-12 && drop <= amps * r * (1.0 + 1e-9) + 1e-12,
            "seed {seed}: {drop} against the series {}",
            amps * r
        );
    }
}

#[test]
fn one_thread_solves_as_eight_do() {
    let run = |threads: usize| {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        pool.install(|| {
            (0..CASES)
                .map(|seed| {
                    let (mut p, _, _) = rail(seed);
                    p.sheets.push(Sheet {
                        layer: 0,
                        copper: rect(0, 0, 10 * MM, 10 * MM),
                        g_square: G,
                        origin: None,
                    });
                    let s = solve(&p).unwrap();
                    (s.loads[0].map(f64::to_bits), s.iterations)
                })
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(run(1), run(8));
}
