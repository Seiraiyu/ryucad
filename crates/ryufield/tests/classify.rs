//! The octree's classification against brute force (design 1480,
//! "Testing"): no cell proven full holds an outside sample, no cell
//! proven empty an inside one, over seeded trees of the whole vocabulary.

use ryufield::eval;
use ryufield::testing::seeded;
use ryufield::{Field, Node};
use ryukei::work::Work;

/// Samples a side of every leaf-sized cell: its corners, its centre and
/// the points between, 27 in all.
const SAMPLES: u32 = 3;

#[test]
fn proven_cells_hold_no_sample_of_the_other_sign() {
    let w = Work::unlimited();
    let mut checked = 0u64;
    for seed in 0..24 {
        let node: Node = seeded(seed, 2);
        let Ok(b) = node.bounds() else { continue };
        if b.is_empty() {
            continue;
        }
        // About 24 leaves across the widest side keeps the grid small.
        let side = (0..3).map(|a| b.max[a] - b.min[a]).fold(0.0, f64::max);
        let Ok(f) = Field::new(&node, (side / 24.0).max(1e-4)) else {
            continue;
        };
        f.classify(&w).unwrap();
        let (mut r, mut ch, mut pr) = (Vec::new(), Vec::new(), Vec::new());
        let n = f.cells();
        for x in 0..n {
            for y in 0..n {
                for z in 0..n {
                    let c = [x, y, z].map(i64::from);
                    let Some(full) = f.proven(c, &mut r, &mut ch) else {
                        continue;
                    };
                    for s in 0..SAMPLES.pow(3) {
                        let t = [s % SAMPLES, s / SAMPLES % SAMPLES, s / SAMPLES / SAMPLES]
                            .map(|k| f64::from(k) / f64::from(SAMPLES - 1));
                        let (o, h) = (f.origin(), f.resolution());
                        let p = [0, 1, 2].map(|a| o[a] + (f64::from([x, y, z][a]) + t[a]) * h);
                        let v = eval::point(f.tape(), p, &mut pr);
                        assert!(
                            if full { v <= 0.0 } else { v >= 0.0 },
                            "seed {seed}: cell {c:?} proven {} but {v} at {p:?}",
                            if full { "full" } else { "empty" }
                        );
                        checked += 1;
                    }
                }
            }
        }
    }
    assert!(checked > 100_000, "only {checked} samples");
}
