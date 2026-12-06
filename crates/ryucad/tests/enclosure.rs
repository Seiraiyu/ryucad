//! The buck in its enclosure (ryueda 9.D): the round's ryucad writes
//! (`common/enclosure_round.rs`) replayed on the corpus's `enclosure` with
//! ryueda's PCBA folder (`tests/data/pcba/enclosure`). Nothing interferes
//! and nothing is unchecked; no occurrence places the blank any more and
//! the PCBA stands at its pose; `check` finds no error; and the assembly
//! exports as STEP.

#[path = "common/enclosure.rs"]
mod enclosure;
#[path = "common/enclosure_round.rs"]
mod enclosure_round;

use serde_json::{Value, json};

#[test]
fn the_buck_stands_in_its_enclosure_and_nothing_interferes() {
    let dir = tempfile::tempdir().unwrap();
    let exe = assert_cmd::cargo::cargo_bin("ryucad");
    let root = enclosure::replay(&exe, dir.path(), enclosure_round::script());
    let run = |args: &[&str]| -> Value {
        let v = enclosure::ryucad(&exe, &root, dir.path(), args);
        assert_eq!(v["ok"], true, "ryucad {}: {v}", args.join(" "));
        v["result"].clone()
    };
    let i = run(&["interference", "enclosure"]);
    assert_eq!(i["interferences"], json!([]), "{i}");
    assert_eq!(i["unchecked"], json!([]), "{i}");
    assert!(i["pairs"].as_u64().unwrap() > 20, "{i}");
    let tree = run(&["assembly", "tree", "enclosure"]);
    let text = tree.to_string();
    assert!(
        !text.contains("\"part\":\"blank\""),
        "the blank still stands: {text}"
    );
    let board = tree["instances"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == "board")
        .unwrap();
    assert_eq!(
        board["pose"]["origin_m"],
        json!([0.004, 0.004, 0.006]),
        "{board}"
    );
    let check = run(&["check"]);
    assert_eq!(check["errors"], 0, "{check}");
    let stp = dir.path().join("enclosure.stp");
    run(&[
        "export",
        "enclosure",
        "--out",
        stp.to_str().unwrap(),
        "--schema",
        "ap214",
        "--unit",
        "mm",
    ]);
    assert!(std::fs::metadata(&stp).unwrap().len() > 0);
}
