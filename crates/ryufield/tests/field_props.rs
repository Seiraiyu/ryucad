//! Seeded trees of the whole vocabulary through the kernel (release only:
//! `cargo test -p ryufield --release --test field_props`; ignored in debug
//! builds, where they take minutes).

use ryufield::testing::seeded;
use ryufield::{Field, Node};
use ryukei::work::Work;

const SEEDS: u64 = 120;

/// Every seeded tree that builds meshes closed, oriented and manifold;
/// its raw mesh's volume lies within the octree's certified bound; and
/// simplified, it stays closed.
#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn every_seeded_tree_meshes_closed_within_its_bound() {
    let w = Work::unlimited();
    let mut built = 0;
    for seed in 0..SEEDS {
        let node = seeded(seed, 3);
        let Ok(f) = Field::new(&node, 4e-4) else {
            continue;
        };
        let c = f.classify(&w).unwrap();
        let m = f.mesh(&c, &w).unwrap();
        m.check().unwrap_or_else(|e| panic!("seed {seed}: {e:?}"));
        let v = f.volume(&c);
        let mv = m.volume();
        assert!(
            (mv - v.value).abs() <= v.bound * (1.0 + 1e-9) + 1e-18,
            "seed {seed}: mesh {mv} against {v:?}"
        );
        let s = m.simplify(&f, 1e-5, &w).unwrap();
        s.check()
            .unwrap_or_else(|e| panic!("seed {seed} simplified: {e:?}"));
        built += 1;
    }
    assert!(built * 10 >= SEEDS * 9, "only {built} of {SEEDS} built");
}

/// `vol(A) + vol(B) = vol(A ∪ B) + vol(A ∩ B)`, each within its bound.
#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn volumes_add_up_within_their_bounds() {
    let w = Work::unlimited();
    let vol = |n: &Node| {
        let f = Field::new(n, 4e-4).unwrap();
        f.volume(&f.classify(&w).unwrap())
    };
    for seed in 0..SEEDS / 4 {
        let (a, b) = (seeded(seed, 2), seeded(seed + 1000, 2));
        if Field::new(&a, 4e-4).is_err() || Field::new(&b, 4e-4).is_err() {
            continue;
        }
        let u = Node::Union(vec![a.clone(), b.clone()]);
        let i = Node::Intersect(vec![a.clone(), b.clone()]);
        let [va, vb, vu, vi] = [&a, &b, &u, &i].map(vol);
        let lhs = va.value + vb.value - vu.value - vi.value;
        let slack = va.bound + vb.bound + vu.bound + vi.bound;
        assert!(
            lhs.abs() <= slack * (1.0 + 1e-9),
            "seed {seed}: {lhs} beyond {slack}"
        );
    }
}
