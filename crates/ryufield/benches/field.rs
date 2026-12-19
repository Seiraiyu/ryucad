//! The kernel's steps over the gate's infill in miniature
//! (`ryufield::testing::infill_cube`, 12 mm at 0.2 mm):
//! `cargo bench -p ryufield`.

use divan::Bencher;
use ryufield::testing::infill_cube;
use ryufield::{Classified, Field, FieldMesh};
use ryukei::work::Work;

fn main() {
    divan::main();
}

fn field() -> Field {
    Field::new(&infill_cube(), 2e-4).unwrap()
}

#[divan::bench(sample_count = 10)]
fn compile() -> Field {
    field()
}

#[divan::bench(sample_count = 10)]
fn classify(b: Bencher) {
    let f = field();
    b.bench(|| f.classify(&Work::unlimited()).unwrap());
}

#[divan::bench(sample_count = 10)]
fn mesh(b: Bencher) {
    let f = field();
    let c: Classified = f.classify(&Work::unlimited()).unwrap();
    b.bench(|| f.mesh(&c, &Work::unlimited()).unwrap());
}

#[divan::bench(sample_count = 3)]
fn simplify(b: Bencher) {
    let f = field();
    let c = f.classify(&Work::unlimited()).unwrap();
    let m: FieldMesh = f.mesh(&c, &Work::unlimited()).unwrap();
    println!("raw: {} triangles", m.triangles.len());
    let s = m.simplify(&f, &c, 2e-5, &Work::unlimited()).unwrap();
    println!("simplified: {} triangles", s.triangles.len());
    b.bench(|| m.simplify(&f, &c, 2e-5, &Work::unlimited()).unwrap());
}
