//! BOM workbooks against an independent reader (ryucad 50.D, design 1500
//! phase 7, question 2096): every seeded structure's workbook that ryupdm
//! writes, and a priced one with a JLCMC sheet written through ryucad,
//! opened by openpyxl: its sheets, every cell's value and type against the
//! CSV's, each row's outline level, the frozen header, bold, and the price
//! number format. Devcontainer only:
//! `cargo test -p ryukei-bench --features xlsx --release --test xlsx -- --nocapture`.
//! The Python is `RYUCAD_XLSX_PYTHON`, else the devcontainer's
//! `/opt/usd/bin/python`; without it or openpyxl the test says why and
//! passes, unless `RYUCAD_REQUIRE_OPENPYXL=1`.

use ryucad::doc::assembly::Rev;
use ryucad::doc::project::Project;
use ryukei_testkit::Lcg;
use ryupdm::bom::{self, xlsx};
use ryupdm::structure::{Cache, Reader};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn python() -> String {
    std::env::var("RYUCAD_XLSX_PYTHON").unwrap_or_else(|_| "/opt/usd/bin/python".into())
}

/// Whether openpyxl is there to read with; fails instead of skipping
/// with `RYUCAD_REQUIRE_OPENPYXL=1`.
fn available() -> bool {
    let ok = std::process::Command::new(python())
        .args(["-c", "import openpyxl"])
        .output()
        .is_ok_and(|o| o.status.success());
    if !ok {
        assert!(
            std::env::var("RYUCAD_REQUIRE_OPENPYXL").as_deref() != Ok("1"),
            "{} can't import openpyxl, and RYUCAD_REQUIRE_OPENPYXL=1",
            python()
        );
        eprintln!("skipped: {} can't import openpyxl", python());
    }
    ok
}

fn reference(dir: &Path, files: &[PathBuf]) -> Vec<Value> {
    let manifest = dir.join("manifest.json");
    std::fs::write(&manifest, json!({ "files": files }).to_string()).unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/xlsx/reference.py");
    let out = std::process::Command::new(python())
        .arg(&script)
        .arg(&manifest)
        .output()
        .unwrap_or_else(|e| panic!("{}: {e}", python()));
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

/// RFC 4180 text into rows of fields.
fn split_csv(text: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let (mut row, mut cell, mut quoted, mut chars) =
        (Vec::new(), String::new(), false, text.chars().peekable());
    while let Some(c) = chars.next() {
        match (quoted, c) {
            (true, '"') if chars.peek() == Some(&'"') => {
                chars.next();
                cell.push('"');
            }
            (true, '"') => quoted = false,
            (false, '"') => quoted = true,
            (false, ',') => row.push(std::mem::take(&mut cell)),
            (false, '\n') => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            (_, c) => cell.push(c),
        }
    }
    rows
}

/// What a CSV row's cell should read as: empty, or its text and type
/// (numbers in the numeric columns as openpyxl gives them back).
fn want(header: &[String], numeric: &[&str], row: &[String]) -> Vec<Value> {
    let mut out: Vec<Value> = header
        .iter()
        .zip(row)
        .map(|(h, c)| {
            if c.is_empty() {
                json!([null, "empty"])
            } else if numeric.contains(&h.as_str()) && xlsx::is_decimal(c) {
                let f: f64 = c.parse().unwrap();
                json!([f, "number"])
            } else {
                json!([c, "text"])
            }
        })
        .collect();
    while out.last() == Some(&json!([null, "empty"])) {
        out.pop();
    }
    out
}

/// openpyxl's cells, numbers as values and trailing empties dropped.
fn got(row: &Value) -> Vec<Value> {
    let mut out: Vec<Value> = row
        .as_array()
        .unwrap()
        .iter()
        .map(|c| match c[1].as_str().unwrap() {
            "number" => json!([c[0].as_str().unwrap().parse::<f64>().unwrap(), "number"]),
            _ => c.clone(),
        })
        .collect();
    while out.last() == Some(&json!([null, "empty"])) {
        out.pop();
    }
    out
}

fn check(sheet: &Value, name: &str, csv: &str, numeric: &[&str], levels: &[u64]) {
    assert_eq!(sheet["name"], name);
    assert_eq!(sheet["freeze"], "A2", "{name}");
    assert_eq!(sheet["bold_header"], true, "{name}");
    let rows = split_csv(csv);
    let header = &rows[0];
    let read = sheet["rows"].as_array().unwrap();
    assert_eq!(read.len(), rows.len(), "{name}: rows");
    let head: Vec<Value> = header.iter().map(|h| json!([h, "text"])).collect();
    assert_eq!(got(&read[0]), head, "{name}: header");
    for (i, (r, w)) in read[1..].iter().zip(&rows[1..]).enumerate() {
        assert_eq!(got(r), want(header, numeric, w), "{name}: row {}", i + 2);
    }
    let lv: Vec<u64> = sheet["levels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l.as_u64().unwrap())
        .collect();
    assert_eq!(&lv[1..], levels, "{name}: outline levels");
}

#[test]
fn openpyxl_reads_every_bom_workbook() {
    if !available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let mut files = Vec::new();
    let mut expected = Vec::new();
    let mut g = Lcg::new(0x626f_6d30);
    for _ in 0..64 {
        let bytes: Vec<u8> = (0..64).map(|_| g.next_u64() as u8).collect();
        let st = ryucad_doc::doc::fixtures::structure(&bytes);
        let project = Project::load_from(Path::new(""), &st.files).unwrap();
        let config = ryupdm::config::Config::read(&st.files).unwrap();
        let mut cache = Cache::new();
        let mut r = Reader::new(&st.files, &project, None, None, &mut cache);
        for part in project.parts.keys() {
            let row = bom::tree(&mut r, part, &Rev::Working, None).unwrap();
            let rows = bom::flat(&row, &config);
            let tree = xlsx::tree(&row, &config, None);
            let levels: Vec<u64> = tree.lines.iter().map(|l| u64::from(l.outline)).collect();
            let book = xlsx::write(&[tree, xlsx::flat(&rows, &config, None)]).unwrap();
            let f = dir.path().join(format!("{}.xlsx", files.len()));
            std::fs::write(&f, book).unwrap();
            files.push(f);
            expected.push((
                bom::csv_tree(&row, &config),
                bom::csv_flat(&rows, &config),
                levels,
            ));
        }
    }
    let read = reference(dir.path(), &files);
    assert_eq!(read.len(), files.len());
    for (book, (tree, flat, levels)) in read.iter().zip(&expected) {
        let sheets = book["sheets"].as_array().unwrap();
        assert_eq!(sheets.len(), 2);
        check(&sheets[0], "Indented", tree, &xlsx::NUMERIC_COLUMNS, levels);
        let flat_numeric: Vec<&str> = xlsx::NUMERIC_COLUMNS
            .iter()
            .copied()
            .filter(|c| *c != "item")
            .collect();
        let n = flat.lines().count() - 1;
        check(&sheets[1], "Flat", flat, &flat_numeric, &vec![0; n]);
    }
    println!("openpyxl read {} workbooks", files.len());
}

/// A priced workbook written through ryucad: prices are numbers in the
/// price format, totals follow, the JLCMC sheet holds its template's
/// columns.
#[test]
fn openpyxl_reads_a_priced_workbook_with_its_jlcmc_sheet() {
    use ryucad::components::cache::{Break, Model, Series, write_series};
    if !available() {
        return;
    }
    let call = |s: &mut ryucad::session::Session, m: &str, p: Value| {
        ryucad::server::handle(s, ryucad::proto::Request::from_rpc(m, Some(p)).unwrap())
            .unwrap_or_else(|e| panic!("{m}: {e}"))
    };
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    ryucad::doc::project::write_json(
        &dir.path().join("components.json"),
        &json!({"format": 1, "kind": "ryucad.components", "series": {
            "EDLA": {"family": "socket_head_screw", "sizes": {"M3": {
                "head_diameter": "5.5 mm", "head_height": "3 mm",
                "socket_across_flats": "2.5 mm", "socket_depth": "1.3 mm"}}}}}),
    )
    .unwrap();
    let cache = tempfile::tempdir().unwrap();
    let model = |mpn: &str, unit: &str| Model {
        mpn: mpn.into(),
        code: "EDLA-S1".into(),
        params: Default::default(),
        prices: vec![Break {
            quantity: 1,
            unit: unit.into(),
        }],
    };
    write_series(
        cache.path(),
        &Series {
            source: "jlcmc".into(),
            series: "EDLA".into(),
            title: "Socket head".into(),
            category: "E02".into(),
            url: "https://jlcmc.com/product/s/E02/EDLA/x".into(),
            datasheet: String::new(),
            currency: "USD".into(),
            fetched_at: 0,
            attributes: Default::default(),
            models: vec![
                model("EDLA-S1-M3-L8", "0.0105"),
                model("EDLA-S1-M3-L12", "0.0120"),
            ],
        },
    )
    .unwrap();
    let mut s = ryucad::session::Session::open(dir.path()).unwrap();
    s.set_components_root(cache.path().to_path_buf());
    call(
        &mut s,
        "part.create",
        json!({"part": "frame", "kind": "assembly"}),
    );
    for (mpn, id) in [
        ("EDLA-S1-M3-L8", "a"),
        ("EDLA-S1-M3-L8", "b"),
        ("EDLA-S1-M3-L12", "c"),
    ] {
        call(
            &mut s,
            "components.place",
            json!({"source": mpn, "into": "frame", "id": id}),
        );
    }
    let out = tempfile::tempdir().unwrap();
    let f = out.path().join("priced.xlsx");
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
        Some(f.to_str().unwrap()),
    )
    .unwrap();
    assert_eq!(a.result["out"], json!(f));
    let read = reference(out.path(), std::slice::from_ref(&f));
    let sheets = read[0]["sheets"].as_array().unwrap();
    let names: Vec<&str> = sheets.iter().map(|s| s["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Indented", "Flat", "JLCMC"]);
    let flat = &sheets[1];
    let rows = flat["rows"].as_array().unwrap();
    let total = rows.last().unwrap();
    assert!(
        total
            .as_array()
            .unwrap()
            .contains(&json!(["total", "text"])),
        "{total}"
    );
    assert!(
        total
            .as_array()
            .unwrap()
            .contains(&json!(["0.033", "number"])),
        "{total}"
    );
    let formats: Vec<&str> = flat["formats"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f.as_str().unwrap())
        .collect();
    assert!(formats.contains(&"0.00######"), "{formats:?}");
    let jlcmc = &sheets[2]["rows"].as_array().unwrap();
    assert_eq!(
        got(&jlcmc[0]),
        [
            json!(["*Customer Part #", "text"]),
            json!(["JLCMC Part #", "text"]),
            json!(["*Product Description", "text"]),
            json!(["*Quantity", "text"]),
            json!(["Remark", "text"]),
        ]
    );
    let l8 = jlcmc
        .iter()
        .find(|r| r[1][0] == "EDLA-S1-M3-L8")
        .unwrap_or_else(|| panic!("{jlcmc:?}"));
    assert_eq!(l8[3], json!(["2", "number"]));
}
