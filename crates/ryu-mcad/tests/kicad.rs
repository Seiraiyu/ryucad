//! `model_pose` against KiCad 9.0.8's own placement of a model
//! (`tests/data/kicad/poses.txt`, written by `scripts/kicad-model-poses.sh`
//! from `poses.kicad_pcb`): every footprint's 1 x 2 x 3 mm box, turned
//! and offset as that board says, lands in the bounds KiCad's STEP put
//! it, to the file's 0.1 µm.

use ryu_mcad::{Model, ModelRef, Part, Side, model_pose};

/// What `poses.kicad_pcb` gives each footprint: its rotation, side,
/// model offset (nm) and model rotation (millidegrees), as KiCad writes
/// them.
fn footprint(r: &str) -> (i64, Side, [i64; 3], [i64; 3]) {
    let turned = ([500_000, -500_000, 250_000], [10_000, 20_000, 30_000]);
    match r {
        "C1" => (0, Side::Top, [0; 3], [0; 3]),
        "C2" => (0, Side::Top, [1_000_000, 2_000_000, 3_000_000], [0; 3]),
        "C3" => (0, Side::Top, [0; 3], [0, 0, 30_000]),
        "C4" => (0, Side::Top, [0; 3], [30_000, 0, 0]),
        "C5" => (0, Side::Top, [0; 3], [0, 30_000, 0]),
        "C6" => (0, Side::Top, turned.0, turned.1),
        "C7" => (45_000, Side::Top, turned.0, turned.1),
        "C8" => (0, Side::Bottom, turned.0, turned.1),
        _ => panic!("{r}"),
    }
}

/// KiCad seats a bottom part's model 1.68 mm below a top part's: the
/// test board has no stackup, and KiCad's export puts its copper and
/// mask (85 µm a side) outside its 1.51 mm substrate.
const SEATS_NM: i64 = 1_680_000;

#[test]
fn model_pose_places_models_where_kicad_does() {
    let text = include_str!("data/kicad/poses.txt");
    let mut seen = 0;
    for line in text.lines().filter(|l| !l.starts_with('#')) {
        let f: Vec<&str> = line.split_whitespace().collect();
        let um: Vec<f64> = f[1..].iter().map(|v| v.parse().unwrap()).collect();
        let (rot, side, offset, mrot) = footprint(f[0]);
        let part = Part {
            designator: f[0].into(),
            value: String::new(),
            footprint: "Ryu:Box".into(),
            at: [(um[0] * 1e3) as i64, (um[1] * 1e3) as i64],
            rotation_mdeg: rot,
            side,
            dnp: false,
            models: vec![],
        };
        let model = Model {
            model: ModelRef::Step {
                file: "models/box_1x2x3.step".into(),
                blake3: "x".into(),
            },
            offset_nm: offset,
            rotation_mdeg: mrot,
            scale_ppm: [1_000_000; 3],
        };
        let pose = model_pose(&part, &model, SEATS_NM).unwrap();
        let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
        for c in 0..8 {
            let corner = [
                if c & 1 == 0 { 0.0 } else { 0.001 },
                if c & 2 == 0 { 0.0 } else { 0.002 },
                if c & 4 == 0 { 0.0 } else { 0.003 },
            ];
            let p = pose.apply(corner);
            for i in 0..3 {
                lo[i] = lo[i].min(p[i] * 1e6);
                hi[i] = hi[i].max(p[i] * 1e6);
            }
        }
        let ours = [lo[0], lo[1], lo[2], hi[0], hi[1], hi[2]];
        for (i, (a, k)) in ours.iter().zip(&um[2..]).enumerate() {
            assert!(
                (a - k).abs() <= 0.2,
                "{} bound {i}: ours {a:.1} µm, KiCad's {k:.1}",
                f[0]
            );
        }
        seen += 1;
    }
    assert_eq!(seen, 8);
}
