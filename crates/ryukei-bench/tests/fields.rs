//! ryufield's meshes against the references (design 1480, plan 1.A):
//! seeded field bodies and the gate's infill in miniature, meshed raw and
//! simplified, written by ryuformats as 3MF and binary STL; lib3mf reads
//! each 3MF strictly with no warnings and OCCT's STL reader each STL
//! closed, both to the volume ryufield's mesh encloses, and the raw
//! meshes' volumes within the octree's certified bound. Devcontainer only:
//! `cargo test -p ryukei-bench --features occt,formats --release --test fields -- --nocapture`.

use ryufield::testing::{infill_cube, seeded};
use ryufield::{Field, FieldMesh};
use ryuformats::stl::{self, Stl};
use ryuformats::threemf::{self, ThreeMf};
use ryuformats::{Product, Scene, Solid, Unit};
use ryukei::work::Work;
use ryukei_bench::{lib3mf, occt};
use std::sync::Arc;

/// A one-solid scene of `m`, in metres in the scene.
fn scene(f: &Field, m: &FieldMesh) -> Scene {
    Scene {
        products: vec![Product {
            id: "F-1".into(),
            name: "Field".into(),
            part: "f".into(),
            solids: vec![Solid {
                name: "infill".into(),
                mesh: Arc::new(m.to_body_mesh(&f.normals(m))),
                surface: false,
            }],
            children: vec![],
        }],
    }
}

/// Within the rounding of f32 coordinates in millimetres.
fn agree(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-5 * b.abs().max(1e-9)
}

#[test]
fn the_references_read_every_field_mesh() {
    let dir = tempfile::tempdir().unwrap();
    let w = Work::unlimited();
    let mut cases: Vec<(String, ryufield::Node, f64)> = (0..24)
        .map(|s| (format!("seed {s}"), seeded(s, 2), 4e-4))
        .collect();
    cases.push(("infill".into(), infill_cube(), 2e-4));
    let mut wrong = Vec::new();
    let mut read = 0;
    for (name, node, res) in cases {
        let Ok(f) = Field::new(&node, res) else {
            continue;
        };
        let c = f.classify(&w).unwrap();
        let raw = f.mesh(&c, &w).unwrap();
        if raw.triangles.is_empty() {
            continue;
        }
        let bound = f.volume(&c);
        assert!(
            (raw.volume() - bound.value).abs() <= bound.bound,
            "{name}: {} beyond {bound:?}",
            raw.volume()
        );
        let small = raw.simplify(&f, &c, res / 10.0, &w).unwrap();
        for (kind, m) in [("raw", &raw), ("simplified", &small)] {
            // Millimetres: the mesh's volume in mm³.
            let want = m.volume() * 1e9;
            let s = scene(&f, m);
            let path = dir.path().join(format!("{name}-{kind}.3mf"));
            let mut bytes = Vec::new();
            threemf::write(&s, &ThreeMf::default(), &mut bytes).unwrap();
            std::fs::write(&path, bytes).unwrap();
            match lib3mf::read(&path) {
                Ok(r)
                    if r.warnings.is_empty()
                        && r.unit == "millimeter"
                        && r.triangles == m.triangles.len() as u64
                        && agree(r.volume, want) => {}
                other => wrong.push(format!("{name} {kind} 3MF: {want} against {other:?}")),
            }
            let path = dir.path().join(format!("{name}-{kind}.stl"));
            let mut bytes = Vec::new();
            stl::write(
                &s,
                &Stl {
                    unit: Unit::Millimeter,
                    ..Stl::default()
                },
                &mut bytes,
            )
            .unwrap();
            std::fs::write(&path, bytes).unwrap();
            match occt::read_stl(&path) {
                Ok(o) if o.closed() && agree(o.soup().volume_and_area().0, want) => {}
                Ok(o) => wrong.push(format!(
                    "{name} {kind} STL: {want} against {:?}, closed {}",
                    o.soup().volume_and_area(),
                    o.closed()
                )),
                Err(e) => wrong.push(format!("{name} {kind} STL: {e}")),
            }
            read += 1;
        }
    }
    println!("{read} meshes read by lib3mf and OCCT");
    assert!(read >= 40, "only {read} meshes to read");
    assert!(wrong.is_empty(), "{wrong:#?}");
}
