//! The test models of ryueda's and ryucad's PCBA tests (ryueda 9.B,
//! design 1037, question 1401): boxes and a cylinder built with ryukei
//! and written by ryustep as AP214 in millimetres, committed under
//! `crates/ryueda/tests/data/models/`. With `UPDATE_MODELS=1` this test
//! writes them; otherwise it checks the committed bytes are what it
//! writes now, and that each reads back as one valid solid.

use ryukei::check::check;
use ryukei::geom::Rigid;
use ryukei::name::OpKey;
use ryukei::primitive;
use ryukei::topo::Body;
use ryustep::schema::Schema;
use ryustep::{LengthUnit, Product, ReadOptions, WriteModel, WriteOptions, read, write};
use std::path::PathBuf;

const MM: f64 = 1e-3;

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ryueda/tests/data/models")
}

/// Each model: its file stem and its body.
fn models() -> Vec<(&'static str, Body)> {
    let id = Rigid::IDENTITY;
    vec![
        // Asymmetric on purpose: a wrong rotation order shows.
        (
            "box_1x2x3",
            primitive::block(OpKey(1), MM, 2.0 * MM, 3.0 * MM, &id)
                .unwrap()
                .0,
        ),
        (
            "box_2x2x1",
            primitive::block(OpKey(2), 2.0 * MM, 2.0 * MM, MM, &id)
                .unwrap()
                .0,
        ),
        (
            "cyl_5x10",
            primitive::cylinder(OpKey(3), 2.5 * MM, 10.0 * MM, &id)
                .unwrap()
                .0,
        ),
    ]
}

fn written(stem: &str, b: &Body) -> Vec<u8> {
    write(
        &WriteModel {
            products: vec![Product {
                id: stem.into(),
                name: stem.into(),
                bodies: vec![b.clone()],
                children: vec![],
                ..Default::default()
            }],
        },
        &WriteOptions {
            schema: Schema::Ap214,
            unit: LengthUnit::Millimeter,
            file_name: format!("{stem}.step"),
            time_stamp: "2026-01-01T00:00:00".into(),
            ..WriteOptions::default()
        },
    )
    .unwrap()
}

#[test]
fn the_test_models_are_as_committed() {
    let update = std::env::var("UPDATE_MODELS").is_ok_and(|v| v == "1");
    for (stem, body) in models() {
        let bytes = written(stem, &body);
        let path = dir().join(format!("{stem}.step"));
        if update {
            std::fs::write(&path, &bytes).unwrap();
        }
        let committed = std::fs::read(&path)
            .unwrap_or_else(|e| panic!("{}: {e} (UPDATE_MODELS=1 writes it)", path.display()));
        assert!(
            committed == bytes,
            "{stem}.step isn't what this test writes: UPDATE_MODELS=1"
        );
        let m = read(
            &committed,
            &ReadOptions {
                key: OpKey(9),
                heal: Default::default(),
            },
        )
        .unwrap();
        assert_eq!(m.bodies.len(), 1, "{stem}");
        let b = m.bodies[0].result.clone().unwrap().0;
        assert_eq!(check(&b), [], "{stem}");
    }
}
