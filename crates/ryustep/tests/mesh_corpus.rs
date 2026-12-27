//! A pinned corpus body meshed finely (#1602): the Voron Switchwire's
//! front toolhead, whose faces' domains are built from tens of thousands
//! of boundary points each. Needs `sh scripts/fetch-corpus.sh` (the file
//! is GPL-3.0, never committed); skipped without it, unless
//! `RYUCAD_REQUIRE_CORPUS=1` makes a missing one fail.

use ryukei::mesh::{MeshParams, tessellate_with};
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
    // Within a budget: 7.6 M units. Its mesh took 43 s in release on
    // cox-worker-4 once large faces' domains went in a batch (ryukei 36.F,
    // #1810), against 215 s before, run alternately on that box; 1,581,528
    // triangles against 1,582,186.
    let w = Work::default().with_budget(20_000_000);
    let m = tessellate_with(&body, &params, &w).unwrap();
    // One face is a BadDomain fault at every chord (not #1602's).
    assert_eq!(m.faults.len(), 1, "{:?}", m.faults);
    let n = m.triangles.len() as f64;
    assert!((n / 1_582_186.0 - 1.0).abs() < 0.01, "{n} triangles");
    // A smaller budget stops it, in the round that passes it.
    let w = Work::default().with_budget(1_000_000);
    assert!(matches!(
        tessellate_with(&body, &params, &w),
        Err(ryukei::Error::BudgetExceeded { .. })
    ));
}
