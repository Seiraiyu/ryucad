//! The buck's PCBA through both products (ryueda 9.B, design 1037):
//! the document ryueda's `board mcad` writes (`tests/data/pcba/
//! buck.pcba.json`, which ryueda's determinism test holds to what it
//! writes now), imported, the assembly exported as STEP AP214 in
//! millimetres, and that file imported flattened into another project:
//! a solid per placed model and the board's, the board's volume the
//! blank's.

use ryu_mcad as mcad;
use ryucad::doc::assembly::Rev;
use ryucad::doc::id::Id;
use ryucad::proto::Request;
use ryucad::server::{handle, init};
use ryucad::session::Session;
use serde_json::{Value, json};
use std::path::Path;

fn call(s: &mut Session, method: &str, params: Value) {
    let req = Request::from_rpc(method, Some(params)).unwrap();
    if let Err(e) = ryucad::server::answer_live(s, None, None, req) {
        panic!("{method}: {e}");
    }
}

fn volumes(s: &mut Session, part: &str) -> Vec<f64> {
    let id = Id::parse(part, "part").unwrap();
    let m = s.model(&id, &Rev::Working).unwrap();
    m.occurrences
        .iter()
        .flat_map(|o| o.solids.iter())
        .map(|sd| {
            ryukei::measure::mass(
                &sd.built.body,
                1.0,
                &ryukei::measure::MassOptions::default(),
            )
            .unwrap()
            .volume
            .value()
        })
        .collect()
}

#[test]
fn the_bucks_pcba_goes_through_step_and_back() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read(here.join("tests/data/pcba/buck.pcba.json")).unwrap();
    let d = mcad::read(&text).unwrap();
    // The document and its models, as `board mcad --out` lays them out.
    let out = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(out.path().join("models")).unwrap();
    for e in std::fs::read_dir(here.join("../ryueda/tests/data/models")).unwrap() {
        let p = e.unwrap().path();
        if p.extension().is_some_and(|x| x == "step") {
            let b = std::fs::read(&p).unwrap();
            let b3 = blake3::hash(&b).to_hex().to_string();
            std::fs::write(out.path().join(format!("models/{b3}.step")), b).unwrap();
        }
    }
    let doc = out.path().join("buck.pcba.json");
    std::fs::write(&doc, &text).unwrap();
    let placed: usize = d
        .parts
        .values()
        .filter(|p| !p.dnp)
        .map(|p| p.models.len())
        .sum();
    assert!(placed >= 3, "the buck's models: {placed}");

    let a_dir = tempfile::tempdir().unwrap();
    init(a_dir.path(), None).unwrap();
    let mut a = Session::open(a_dir.path()).unwrap();
    let v = handle(
        &mut a,
        Request::from_rpc("import", Some(json!({"path": doc, "solid": true}))).unwrap(),
    )
    .unwrap();
    let asm = v["pcba"]["assembly"].as_str().unwrap().to_owned();
    let board = v["pcba"]["board"].as_str().unwrap().to_owned();
    let blank = volumes(&mut a, &board);
    assert_eq!(blank.len(), 1, "{v}");
    let blank = blank[0];

    let stp = out.path().join("buck.stp");
    call(
        &mut a,
        "export",
        json!({"part": asm, "out": stp, "unit": "mm", "schema": "ap214",
               "time_stamp": "2026-01-01T00:00:00"}),
    );

    let b_dir = tempfile::tempdir().unwrap();
    init(b_dir.path(), None).unwrap();
    let mut b = Session::open(b_dir.path()).unwrap();
    let w = handle(
        &mut b,
        Request::from_rpc(
            "import",
            Some(json!({"path": stp, "solid": true, "flatten": true})),
        )
        .unwrap(),
    )
    .unwrap();
    let part = w["parts"][0]["part"].as_str().unwrap().to_owned();
    let got = volumes(&mut b, &part);
    assert_eq!(
        got.len(),
        placed + 1,
        "a solid per placed model and the board's: {w}"
    );
    let nearest = got
        .iter()
        .map(|v| (v - blank).abs() / blank)
        .fold(f64::MAX, f64::min);
    assert!(
        nearest <= 1e-9,
        "the board's volume: {blank} against {got:?}"
    );
}
