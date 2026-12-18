//! Fields from bytes (ryufield, design 1480): a tree of the whole
//! vocabulary, at most three levels, at a resolution between half a
//! millimetre and two millimetres (trees span centimetres, so tens of
//! cells across), classified and meshed under a budget
//! and simplified. A tree is refused with a typed error, or its mesh is
//! closed, oriented and manifold and its volume lies within the octree's
//! certified bound. Any panic is a bug.

#![no_main]

use libfuzzer_sys::fuzz_target;
use ryufield::Field;
use ryufield::testing::{Bytes, node};
use ryukei::work::Work;

fuzz_target!(|data: &[u8]| {
    let mut b = Bytes::new(data);
    let res = b.within(5e-4, 2e-3);
    let tree = node(&mut b, 3);
    let Ok(f) = Field::new(&tree, res) else {
        return;
    };
    // Twenty thousand cells at most, refused whole beyond: enough for
    // every node at a coarse resolution, small enough that an input runs
    // in milliseconds (two million at a tenth of a millimetre made a
    // one-byte input take seconds).
    let w = Work::unlimited().with_budget(20_000);
    let Ok(c) = f.classify(&w) else { return };
    let m = f.mesh(&c, &w).expect("meshing takes no budget");
    m.check().expect("closed, oriented and manifold");
    let v = f.volume(&c);
    assert!((m.volume() - v.value).abs() <= v.bound * (1.0 + 1e-9) + 1e-18);
    // A fuzz-throughput choice, not a limit of simplify: it costs about
    // 15 µs a triangle in release and several times that under the
    // fuzzer, so only meshes under 3,000 triangles are simplified here and
    // an input stays well under a second. Simplify's speed is ryufield
    // 1.C's (question 2060); larger meshes are simplified by the unit
    // tests, `tests/determinism.rs` (the infill cube, 591,832 triangles)
    // and `tests/field_props.rs`.
    if m.triangles.len() < 3_000 {
        let s = m.simplify(&f, res / 10.0, &w).expect("no cancel");
        s.check().expect("simplified, still closed");
    }
});
