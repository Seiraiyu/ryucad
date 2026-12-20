//! Bit-exact determinism. Every CI platform must reproduce the hashes in
//! `tests/golden/determinism.txt`. After a deliberate change, regenerate
//! with `UPDATE_GOLDEN=1 cargo test -p ryufield --test determinism` and
//! review the diff like any other change.

use ryufield::testing::{infill_cube, seeded};
use ryufield::{Field, FieldMesh};
use ryukei::work::Work;
use ryukei_testkit::Golden;

fn hash_mesh(s: &mut ryukei_testkit::Section<'_>, m: &FieldMesh) {
    s.u64(m.positions.len() as u64);
    for p in &m.positions {
        for x in p {
            s.f64(*x);
        }
    }
    for t in &m.triangles {
        for v in t {
            s.u64(u64::from(*v));
        }
    }
    s.u64(m.hidden.len() as u64);
    for l in &m.hidden {
        for x in l {
            s.u64(u64::from(*x));
        }
    }
    s.u64(m.uncertain);
    s.f64(m.vertex_error);
}

#[test]
fn determinism() {
    let mut golden = Golden::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/golden/determinism.txt"
    ));
    let w = Work::unlimited();
    // Tapes, octrees, volumes and meshes of seeded trees.
    for seed in 0..24u64 {
        let node = seeded(seed, 2);
        let Ok(f) = Field::new(&node, 5e-4) else {
            continue;
        };
        golden.section("tapes").bytes(&f.tape().bytes());
        let c = f.classify(&w).unwrap();
        {
            let mut s = golden.section("octrees");
            s.u64(c.spent);
            s.u64(c.full as u64);
            for l in &c.leaves {
                for x in l {
                    s.u64(u64::from(*x));
                }
            }
        }
        let v = f.volume(&c);
        let mut s = golden.section("volumes");
        s.f64(v.value);
        s.f64(v.bound);
        let m = f.mesh(&c, &w).unwrap();
        hash_mesh(&mut golden.section("meshes"), &m);
        for n in f.normals(&m, &c) {
            for x in n {
                golden.section("normals").f64(x);
            }
        }
    }
    // The gate's infill in miniature, meshed and simplified.
    let f = Field::new(&infill_cube(), 2e-4).unwrap();
    let c = f.classify(&w).unwrap();
    let m = f.mesh(&c, &w).unwrap();
    hash_mesh(&mut golden.section("infill"), &m);
    let s = m.simplify(&f, &c, 2e-5, &w).unwrap();
    hash_mesh(&mut golden.section("simplified"), &s);
    golden.finish();
}
