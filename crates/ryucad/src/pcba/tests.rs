//! PCBA imports (ryueda 9.B): planning, refusals, heights and updates,
//! against `ryu_mcad::testing::two_parts()` and the committed test
//! models.

use crate::testing::{call, fresh};
use ryu_mcad as mcad;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub(crate) fn model_bytes(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../ryueda/tests/data/models")
            .join(format!("{name}.step")),
    )
    .unwrap()
}

/// `two_parts()` with U1's model the real box, its bytes beside it.
pub(crate) fn two_parts() -> (mcad::Pcba, Vec<u8>) {
    let bytes = model_bytes("box_1x2x3");
    let b3 = blake3::hash(&bytes).to_hex().to_string();
    let mut d = mcad::testing::two_parts();
    let u1 = d.parts.get_mut("s1/u1").unwrap();
    u1.models[0].model = mcad::ModelRef::Step {
        file: format!("models/{b3}.step"),
        blake3: b3,
    };
    (d, bytes)
}

/// The document and its model laid out in a folder outside the project;
/// the document's path.
pub(crate) fn laid_out(d: &mcad::Pcba, model: &[u8]) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("models")).unwrap();
    for p in d.parts.values() {
        for m in &p.models {
            if let mcad::ModelRef::Step { file, .. } = &m.model {
                std::fs::write(dir.path().join(file), model).unwrap();
            }
        }
    }
    let path = dir.path().join("two.pcba.json");
    std::fs::write(&path, mcad::to_text(d)).unwrap();
    (dir, path)
}

fn import(s: &mut crate::session::Session, path: &Path, extra: Value) -> crate::error::Result<Value> {
    let mut p = json!({"path": path.to_string_lossy(), "solid": true});
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    call(s, "import", p)
}

#[test]
fn a_pcba_is_an_assembly_of_its_board_and_its_parts() {
    let (d, model) = two_parts();
    let (_out, path) = laid_out(&d, &model);
    let (dir, mut s) = fresh();
    let a = import(&mut s, &path, json!({})).unwrap();
    assert_eq!(a["pcba"]["assembly"], "two", "{a}");
    assert_eq!(a["pcba"]["board"], "two-board");
    assert!(dir.path().join("imports/two.pcba.json").is_file());
    let models = a["pcba"]["models"].as_array().unwrap();
    assert_eq!(models.len(), 1);
    assert!(dir.path().join(models[0]["file"].as_str().unwrap()).is_file());
    let p = s.project();
    let asm = p.part(&crate::doc::id::Id::parse("two", "part").unwrap()).unwrap();
    let instances: Vec<_> = asm
        .features
        .values()
        .flatten()
        .filter_map(|f| f.instance())
        .collect();
    // The board, and U1's model; R1 has none.
    assert_eq!(instances.len(), 2);
    let u1 = instances.iter().find(|i| i.pcba.is_some()).unwrap();
    assert_eq!(u1.pcba.as_ref().unwrap().occurrence, "s1/u1");
    assert!(u1.fixed);
    // At (5, 5) mm, turned a quarter, raised 0.1 mm.
    assert_eq!(u1.pose.origin_m, [0.005, 0.005, 0.0001]);
    assert_eq!(u1.pose.x, [0.0, 1.0, 0.0]);
    // Every feature built.
    for part in a["parts"].as_array().unwrap() {
        for f in part["features"].as_array().unwrap() {
            assert_ne!(f["ok"], false, "{f}");
        }
    }
}

#[test]
fn a_dry_run_writes_nothing_and_answers_the_same() {
    let (d, model) = two_parts();
    let (_out, path) = laid_out(&d, &model);
    let (dir, mut s) = fresh();
    let dry = import(&mut s, &path, json!({"dry_run": true})).unwrap();
    assert_eq!(dry["dry_run"], true);
    assert!(!dir.path().join("imports").exists());
    let real = import(&mut s, &path, json!({})).unwrap();
    assert_eq!(dry["pcba"]["assembly"], real["pcba"]["assembly"]);
    assert_eq!(dry["parts"].as_array().unwrap().len(), real["parts"].as_array().unwrap().len());
}

#[test]
fn a_dnp_part_gets_no_instance_and_is_named() {
    let (mut d, model) = two_parts();
    d.parts.get_mut("s1/u1").unwrap().dnp = true;
    let (_out, path) = laid_out(&d, &model);
    let (_dir, mut s) = fresh();
    let a = import(&mut s, &path, json!({})).unwrap();
    assert_eq!(a["pcba"]["dnp"], json!(["s1/u1"]));
}
