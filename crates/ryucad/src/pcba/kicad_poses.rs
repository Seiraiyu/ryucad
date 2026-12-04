//! KiCad's own placement of the test models (ryueda 9.B, plan 1183
//! Task 5): reads the STEP `scripts/kicad-model-poses.sh` had
//! kicad-cli 9.0.8 write for `crates/ryu-mcad/tests/data/kicad/
//! poses.kicad_pcb`, and records each footprint's placed model's bounds
//! in `crates/ryu-mcad/tests/data/kicad/poses.txt`, which `ryu-mcad`'s
//! `kicad` test compares `model_pose` with. Runs only when the script
//! gives it the file (`RYU_KICAD_POSES_STEP`); KiCad isn't needed after.

use crate::import::plan::walk;
use ryukei::geom::{Rigid, UnitVector3};
use ryukei::measure::{Entity, ExtentOptions, extent};
use ryukei::name::OpKey;

/// Each footprint of `poses.kicad_pcb`: its reference and its place in
/// KiCad's frame (y down), millimetres.
const FOOTPRINTS: [(&str, f64, f64); 8] = [
    ("C1", 10.0, 20.0),
    ("C2", 20.0, 20.0),
    ("C3", 30.0, 20.0),
    ("C4", 40.0, 20.0),
    ("C5", 50.0, 20.0),
    ("C6", 60.0, 20.0),
    ("C7", 70.0, 20.0),
    ("C8", 80.0, 20.0),
];

fn sq(v: f64) -> f64 {
    v * v
}

#[test]
fn kicad_poses_are_recorded() {
    let Ok(step) = std::env::var("RYU_KICAD_POSES_STEP") else {
        return;
    };
    let bytes = std::fs::read(&step).unwrap();
    let opened = ryustep::open(&bytes).unwrap();
    let mut found: Vec<([f64; 3], [f64; 3])> = Vec::new();
    // The board's own body: KiCad puts its bottom at z = 0.
    let mut board: Option<([f64; 3], [f64; 3])> = None;
    for w in walk(&opened, "poses.step").unwrap() {
        let Some(k) = w.definition else { continue };
        let held: Vec<usize> = opened
            .held
            .iter()
            .enumerate()
            .filter(|(_, h)| h.definition == Some(k))
            .map(|(i, _)| i)
            .collect();
        let imported = opened.body(
            held[w.body],
            &ryustep::ReadOptions {
                key: OpKey(1),
                heal: Default::default(),
            },
        );
        let body = imported.result.unwrap().0;
        let rigid = match &w.place {
            Some(p) => crate::assembly::pose_rigid(&p.pose).unwrap(),
            None => Rigid::IDENTITY,
        };
        let mut lo = [0.0; 3];
        let mut hi = [0.0; 3];
        for (i, d) in [UnitVector3::X, UnitVector3::Y, UnitVector3::Z]
            .into_iter()
            .enumerate()
        {
            let e = extent((&body, Entity::Body, &rigid), d, &ExtentOptions::default()).unwrap();
            lo[i] = e.min.value() * 1e3;
            hi[i] = e.max.value() * 1e3;
        }
        // The board itself spans 90 mm: only the 1 x 2 x 3 mm boxes.
        if hi[0] - lo[0] < 10.0 && hi[1] - lo[1] < 10.0 {
            found.push((lo, hi));
        } else {
            assert!(board.is_none(), "two boards");
            board = Some((lo, hi));
        }
    }
    assert_eq!(found.len(), FOOTPRINTS.len(), "{found:?}");
    // ryueda's frame has the board's top at z = 0. KiCad's board body is
    // the substrate alone and seats models on its copper and mask above
    // it: the datum is where it seats C1, whose model has no offset and
    // no turn.
    let (blo, bhi) = board.expect("the board's body");
    let c1 = found
        .iter()
        .min_by(|a, b| {
            let d = |(l, h): &&([f64; 3], [f64; 3])| {
                sq((l[0] + h[0]) / 2.0 - 10.5) + sq((l[1] + h[1]).abs() / 2.0 - 19.0)
            };
            d(a).total_cmp(&d(b))
        })
        .unwrap();
    let top = c1.0[2];
    // KiCad writes STEP with y up: a footprint at KiCad's y is at -y.
    let up = found.iter().all(|(lo, hi)| lo[1] + hi[1] < 0.0);
    let sign = if up { -1.0 } else { 1.0 };
    let mut lines = vec![
        "# KiCad 9.0.8's placement of box_1x2x3.step (scripts/kicad-model-poses.sh): per footprint,".to_owned(),
        "# its place and its model's bounds, micrometres, in ryueda's frame (y up, the board's top at z = 0)".to_owned(),
        format!("# kicad's STEP y: {}", if up { "up" } else { "down" }),
        format!(
            "# in KiCad's STEP the board's body is z {:.1} to {:.1} and C1 sits at {:.1}; z moved by {:.1}",
            blo[2] * 1e3,
            bhi[2] * 1e3,
            top * 1e3,
            -top * 1e3
        ),
    ];
    for (r, x, y) in FOOTPRINTS {
        let (fx, fy) = (x, sign * y);
        let (lo, hi) = found
            .iter()
            .min_by(|a, b| {
                let d = |(l, h): &&([f64; 3], [f64; 3])| {
                    sq((l[0] + h[0]) / 2.0 - fx) + sq((l[1] + h[1]) / 2.0 - fy)
                };
                d(a).total_cmp(&d(b))
            })
            .unwrap();
        // Up: as found. Down: y negated to ryueda's.
        let (ylo, yhi) = if up { (lo[1], hi[1]) } else { (-hi[1], -lo[1]) };
        let um = |v: f64| format!("{:.1}", v * 1e3);
        lines.push(format!(
            "{r} {} {} {} {} {} {} {} {}",
            um(x),
            um(-y),
            um(lo[0]),
            um(ylo),
            um(lo[2] - top),
            um(hi[0]),
            um(yhi),
            um(hi[2] - top)
        ));
    }
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../ryu-mcad/tests/data/kicad/poses.txt");
    // no session: a test writing its reference file, not a project's.
    std::fs::write(out, lines.join("\n") + "\n").unwrap();
}
