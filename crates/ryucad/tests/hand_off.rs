//! #1511's acceptance (ryucad 50.D, design 1500's Testing), end to end and
//! offline: a stand-in for bc-cad 2.A's enclosure (its files aren't in
//! this repository), with the same hardware: a sheet-metal tray with M3
//! press-in nuts, a lid with clearance holes over them. The fastener
//! check finds the holes unfastened; `fasteners place --all --screw EDLA`
//! fills them from a synced cache (written here, no network); the check
//! passes; the BOM's workbook lists each screw with its MPN and price and
//! a JLCMC sheet; the tray's JLCCNC package counts its press-in nuts.

mod common;

use common::must;
use ryucad::components::cache::{Break, Model, Series, write_series};
use ryucad::session::Session;
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn add(s: &mut Session, part: &str, mut f: Value) -> Value {
    f["part"] = json!(part);
    must(s, "feature.add", f)
}

fn vertex(body: &Value, p: [f64; 3]) -> String {
    body["vertices"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| (0..3).all(|k| (v["point"][k].as_f64().unwrap() - p[k] * 1e-3).abs() < 1e-9))
        .map(|v| v["name"].as_str().unwrap().to_owned())
        .unwrap_or_else(|| panic!("no vertex at {p:?}"))
}

/// Part `bracket`: a 60 × 40 × 1.5 mm base flange `plate` (1 mm inside
/// radius, K 0.44) with a 20 mm edge flange `f` up from its x = 60 edge,
/// and ⌀4.2 holes through the plate at (15, 20) and (35, 20); number
/// 200-0001.
fn bracket(s: &mut Session) {
    must(s, "part.create", json!({"part": "bracket"}));
    add(
        s,
        "bracket",
        json!({"type": "sketch", "id": "s", "plane": "xy"}),
    );
    let pts = [[0.0, 0.0], [60.0, 0.0], [60.0, 40.0], [0.0, 40.0]];
    let mut ops = Vec::new();
    for (i, at) in pts.iter().enumerate() {
        ops.push(json!({"op": "add", "id": format!("p{}", i + 1), "type": "point", "at": at}));
        ops.push(json!({"op": "add", "type": "fix", "a": format!("p{}", i + 1)}));
    }
    for i in 0..4 {
        ops.push(
            json!({"op": "add", "id": format!("l{}", i + 1), "type": "line",
                        "start": format!("p{}", i + 1), "end": format!("p{}", (i + 1) % 4 + 1)}),
        );
    }
    must(
        s,
        "sketch.edit",
        json!({"part": "bracket", "sketch": "s", "ops": ops}),
    );
    add(
        s,
        "bracket",
        json!({"type": "base_flange", "id": "plate", "sketch": "s",
                             "thickness": "1.5 mm", "radius": "1 mm",
                             "allowance": {"k_factor": "0.44"}}),
    );
    let b = must(s, "inspect", json!({"part": "bracket", "feature": "plate"}))["bodies"][0].clone();
    let (a, z) = (vertex(&b, [60.0, 0.0, 1.5]), vertex(&b, [60.0, 40.0, 1.5]));
    let rim = b["edges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| (e["start"] == a && e["end"] == z) || (e["start"] == z && e["end"] == a))
        .map(|e| format!("bracket/plate/{}", e["name"].as_str().unwrap()))
        .expect("the rim");
    add(
        s,
        "bracket",
        json!({"type": "flange", "id": "f", "edges": [rim],
                             "angle": "90 deg", "length": "20 mm"}),
    );
    for (i, x) in [15.0, 35.0].into_iter().enumerate() {
        add(
            s,
            "bracket",
            json!({"type": "point", "id": format!("c{}", i + 1), "by": "coordinates",
                                 "coordinates": [x, 20.0, 1.5]}),
        );
        add(
            s,
            "bracket",
            json!({"type": "hole", "id": format!("h{}", i + 1), "spec": "DIA 4.2 THRU",
                                 "targets": ["plate"],
                                 "places": {"a": {"at": format!("bracket/c{}", i + 1)}}}),
        );
    }
    must(
        s,
        "props.set",
        json!({"part": "bracket", "properties": {"number": "200-0001"}}),
    );
}

/// An M3 press-in nut component `id` for a 1.5 mm sheet, MPN `mpn`.
fn nut(s: &mut Session, id: &str, mpn: &str) {
    must(s, "part.create", json!({"part": id}));
    add(
        s,
        id,
        json!({"type": "component", "id": "component", "family": "press_in_nut",
                      "thread": "iso_metric:M3",
                      "supplier": {"name": "JLCMC", "mpn": mpn},
                      "dimensions": {"body_diameter": "6.4 mm", "body_height": "1.5 mm",
                                     "shank_diameter": "4.2 mm", "shank_height": "1.5 mm"}}),
    );
}

/// Instance `id` of `of` in `frame` at `origin` (mm).
fn place(s: &mut Session, id: &str, of: &str, origin: [f64; 3], fixed: bool) {
    must(
        s,
        "feature.add",
        json!({"part": "frame", "type": "instance", "id": id, "of": of,
                                  "fixed": fixed, "placement": {"origin": origin}}),
    );
}

/// A synced JLCMC cache: EDLA M3 screws at 6, 8, 10 and 12 mm and the
/// EMJM press-in nut, each with a price, fetched at the epoch.
fn cache(dir: &std::path::Path) {
    let model = |mpn: &str, code: &str, unit: &str| Model {
        mpn: mpn.into(),
        code: code.into(),
        params: Default::default(),
        prices: vec![Break {
            quantity: 1,
            unit: unit.into(),
        }],
    };
    let series = |name: &str, title: &str, models: Vec<Model>| Series {
        source: "jlcmc".into(),
        series: name.into(),
        title: title.into(),
        category: "E02".into(),
        url: format!("https://jlcmc.com/product/s/E02/{name}/x"),
        datasheet: String::new(),
        currency: "USD".into(),
        fetched_at: 0,
        attributes: Default::default(),
        models,
    };
    write_series(
        dir,
        &series(
            "EDLA",
            "Socket head",
            ["6", "8", "10", "12"]
                .iter()
                .map(|l| model(&format!("EDLA-S1-M3-L{l}"), "EDLA-S1", "0.0105"))
                .collect(),
        ),
    )
    .unwrap();
    write_series(
        dir,
        &series(
            "EMJM",
            "Press-in nut",
            vec![model("EMJM-S1-M3-1.5", "EMJM-S1", "0.0420")],
        ),
    )
    .unwrap();
}

/// The tray (`bracket`, two ⌀4.2 holes with a press-in nut in each) and
/// its lid (⌀3.4 holes over them) in assembly `frame`, with EDLA's M3
/// head in `components.json` (ryucad ships no supplier's tables).
fn enclosure(dir: &std::path::Path, s: &mut Session) {
    std::fs::write(
        dir.join("components.json"),
        json!({"format": 2, "kind": "ryucad.components", "series": {
            "EDLA": {"family": "socket_head_screw", "sizes": {"M3": {
                "thread": "iso_metric:M3", "head_diameter": "5.5 mm", "head_height": "3 mm",
                "socket_across_flats": "2.5 mm", "socket_depth": "1.3 mm"}}}}})
        .to_string(),
    )
    .unwrap();
    s.reload().unwrap();
    bracket(s);
    nut(s, "nut", "EMJM-S1-M3-1.5");
    must(s, "part.create", json!({"part": "lid"}));
    add(
        s,
        "lid",
        json!({"type": "box", "id": "b", "params": {"x": 50, "y": 40, "z": 3}}),
    );
    for (i, x) in [15.0, 35.0].into_iter().enumerate() {
        add(
            s,
            "lid",
            json!({"type": "point", "id": format!("c{}", i + 1), "by": "coordinates",
                             "coordinates": [x, 20.0, 3.0]}),
        );
        add(
            s,
            "lid",
            json!({"type": "hole", "id": format!("h{}", i + 1), "spec": "DIA 3.4 THRU",
                             "targets": ["b"], "places": {"a": {"at": format!("lid/c{}", i + 1)}}}),
        );
    }
    must(
        s,
        "part.create",
        json!({"part": "frame", "kind": "assembly"}),
    );
    place(s, "b1", "bracket", [0.0, 0.0, 0.0], true);
    place(s, "n1", "nut", [15.0, 20.0, 1.5], false);
    place(s, "n2", "nut", [35.0, 20.0, 1.5], false);
    place(s, "l1", "lid", [0.0, 0.0, 3.0], false);
}

fn codes(findings: &Value) -> Vec<String> {
    findings
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["code"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn the_enclosure_is_fastened_priced_and_packaged_offline() {
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut s = Session::open(dir.path()).unwrap();
    let c = tempfile::tempdir().unwrap();
    cache(c.path());
    s.set_components_root(c.path().to_path_buf());
    enclosure(dir.path(), &mut s);
    // The check finds the lid's holes over the nuts unfastened.
    let before = must(&mut s, "fasteners.check", json!({"part": "frame"}));
    let found = codes(&before["findings"]);
    assert!(
        !found.is_empty() && found.iter().all(|c| c == "hole_unfastened"),
        "{before}"
    );
    // Placed from the cache, the right length for each.
    let v = must(
        &mut s,
        "fasteners.place",
        json!({"part": "frame", "all": true, "screw": "EDLA"}),
    );
    let placed = v["placed"].as_array().unwrap();
    assert_eq!(placed.len(), 2, "{v}");
    let mpn = placed[0]["pieces"][0]["mpn"].as_str().unwrap().to_owned();
    assert!(mpn.starts_with("EDLA-S1-M3-L"), "{v}");
    assert!(
        placed.iter().all(|p| p["pieces"][0]["mpn"] == mpn.as_str()),
        "{v}"
    );
    // The check passes.
    let after = must(&mut s, "fasteners.check", json!({"part": "frame"}));
    assert_eq!(after["findings"], json!([]), "{after}");
    // The workbook: every screw by MPN and price, the nuts too, a JLCMC
    // sheet, a total.
    let out = tempfile::tempdir().unwrap();
    let file = out.path().join("enclosure.xlsx");
    let a = ryucad::bom::workbook_answer(
        &mut s,
        &ryucad::bom::Ask {
            part: Some("frame"),
            rev: None,
            flat: false,
            depth: None,
            format: Some("xlsx"),
            prices: true,
        },
        Some(file.to_str().unwrap()),
    )
    .unwrap();
    assert_eq!(a.result["prices"]["missing"], 0, "{}", a.result);
    // Two screws at 0.0105 and two nuts at 0.0420.
    assert_eq!(
        a.result["prices"]["total"],
        json!({"USD": "0.105"}),
        "{}",
        a.result
    );
    let book: BTreeMap<String, String> =
        ryupdm::package::zip::read(&std::fs::read(&file).unwrap(), 1 << 24, &[])
            .unwrap()
            .into_iter()
            .map(|(n, d)| (n, String::from_utf8(d).unwrap()))
            .collect();
    let flat = &book["xl/worksheets/sheet2.xml"];
    assert!(flat.contains(&format!("<t>{mpn}</t>")), "{flat}");
    assert!(
        flat.contains("<v>0.0105</v>") && flat.contains("<v>0.021</v>"),
        "{flat}"
    );
    assert!(flat.contains("<t>total</t>"), "{flat}");
    let jlcmc = &book["xl/worksheets/sheet3.xml"];
    assert!(jlcmc.contains(&format!("<t>{mpn}</t>")), "{jlcmc}");
    assert!(jlcmc.contains("<t>EMJM-S1-M3-1.5</t>"), "{jlcmc}");
    assert!(book["xl/workbook.xml"].contains("name=\"JLCMC\""));
    // The tray's JLCCNC package: sheet metal, its press-in nuts counted.
    let b = ryucad::manufacture::build(
        &mut s,
        &ryucad::manufacture::Ask {
            part: "bracket".into(),
            service: "jlccnc".into(),
            within: Some("frame".into()),
            ..Default::default()
        },
        "0.0.0",
    )
    .unwrap();
    let summary: Value = serde_json::from_slice(
        &ryupdm::package::zip::read(&b.zip().unwrap(), 1 << 30, &[])
            .unwrap()
            .into_iter()
            .find(|(n, _)| n == "summary.json")
            .unwrap()
            .1,
    )
    .unwrap();
    assert_eq!(summary["process"], "sheet_metal", "{summary}");
    assert_eq!(
        summary["inserts"],
        json!([{"mpn": "EMJM-S1-M3-1.5", "part": "nut", "count": 2}]),
        "{summary}"
    );
}
