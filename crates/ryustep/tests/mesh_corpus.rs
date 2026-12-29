//! A pinned corpus body meshed finely (#1602): the Voron Switchwire's
//! front toolhead, whose faces' domains are built from tens of thousands
//! of boundary points each. Needs `sh scripts/fetch-corpus.sh` (the file
//! is GPL-3.0, never committed); skipped without it, unless
//! `RYUCAD_REQUIRE_CORPUS=1` makes a missing one fail.

use ryukei::mesh::{MeshParams, check_mesh, tessellate_with};
use ryukei::work::Work;
use std::path::{Path, PathBuf};

fn pinned_dir() -> PathBuf {
    match std::env::var_os("RYUCAD_CORPUS") {
        Some(d) => PathBuf::from(d),
        None => Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/corpus"),
    }
}

#[test]
#[cfg_attr(debug_assertions, ignore = "a minute in release, far longer in debug")]
fn the_switchwire_toolhead_meshes_at_two_and_a_half_microns() {
    let path = pinned_dir().join("voron/Switchwire_Assembly_v1_STEP.step");
    let Ok(bytes) = std::fs::read(&path) else {
        assert!(
            std::env::var("RYUCAD_REQUIRE_CORPUS").as_deref() != Ok("1"),
            "{} missing: run scripts/fetch-corpus.sh",
            path.display()
        );
        eprintln!(
            "skipped: {} isn't fetched (sh scripts/fetch-corpus.sh)",
            path.display()
        );
        return;
    };
    let opened = ryustep::open(&bytes).unwrap();
    let k = opened
        .held
        .iter()
        .position(|h| {
            h.definition.is_some_and(|d| {
                &*opened.products.definitions[d].name == "Toolhead Revo Voron Front"
            })
        })
        .expect("the toolhead's body");
    let opts = ryustep::ReadOptions {
        key: ryukei::name::OpKey(0x1602),
        heal: Default::default(),
    };
    let (body, _, _) = opened.body(k, &opts).result.unwrap();
    assert_eq!(body.faces().count(), 718);
    let params = MeshParams::new(2.5e-6, 0.5);
    // Within a budget: 6.3 M units. Large faces' domains go in a batch
    // (ryukei 36.F, #1810), and boundary requests cut only the segments
    // they ask about (38.D, #1843). Before 38.D the mesh took 7.6 M units
    // for 1,581,528 triangles, 219,902 of them on face 480 (19,496 now),
    // whose boundary with face 518 was cut into 196,608.
    let w = Work::default().with_budget(20_000_000);
    let m = tessellate_with(&body, &params, &w).unwrap();
    // Until 38.D face 518 was a BadDomain fault here and at 10 and 20 µm
    // (not at 100), and left the mesh open.
    assert!(m.faults.is_empty(), "{:?}", m.faults);
    assert_eq!(check_mesh(&body, &m), Ok(()));
    let n = m.triangles.len() as f64;
    assert!((n / 1_367_216.0 - 1.0).abs() < 0.01, "{n} triangles");
    // A smaller budget stops it, in the round that passes it.
    let w = Work::default().with_budget(1_000_000);
    assert!(matches!(
        tessellate_with(&body, &params, &w),
        Err(ryukei::Error::BudgetExceeded { .. })
    ));
}
