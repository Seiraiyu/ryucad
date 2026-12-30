//! KiCad's custom rules one at a time (ryueda 16.J, the review of #2386):
//! each of `tests/kicad/one-rule.txt`'s is the only one of the committed
//! project, whose board is imported and checked. No rule stops an import,
//! and what KiCad finds by a rule ryueda finds too, or its import names the
//! rule as not held.
//!
//! The table's `kicad` column is kicad-cli 9.0.8's (`pcb drc
//! --severity-all --all-track-errors`, image `kicad/kicad:9.0.8`): what it
//! finds beyond the board with no rule. The last two are ryueda's findings
//! beyond the same, and its notes on the rule by reason;
//! `UPDATE_MANIFEST=1` writes them after a deliberate change.

use rayon::prelude::*;
use ryu_session::job::Job;
use ryueda::import::request;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn here() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

/// A scope's words in a rule, by its name in the table; `project` is the
/// whole board on a project whose class USB asks 0.3 mm of its own.
fn scope(name: &str) -> &'static str {
    match name {
        "all" | "project" => "",
        "class" => r#"(condition "A.NetClass == 'USB'")"#,
        "inner" => "(layer inner)",
        "outer" => "(layer outer)",
        "two" => r#"(condition "A.NetName == 'SDA' && B.Type == 'Pad'")"#,
        s => panic!("no scope {s}"),
    }
}

/// The board with `rule` alone: its findings by code, and the reasons of
/// the notes that name the rule.
fn imported(at: &str, rule: &str) -> Result<(BTreeMap<String, i64>, Vec<String>), String> {
    let dir = tempfile::tempdir().unwrap();
    let (src, root) = (dir.path().join("kicad"), dir.path().join("ryueda"));
    std::fs::create_dir_all(&src).unwrap();
    std::fs::create_dir_all(&root).unwrap();
    for f in std::fs::read_dir(here().join("tests/data/kicad/project")).unwrap() {
        let f = f.unwrap();
        std::fs::copy(f.path(), src.join(f.file_name())).unwrap();
    }
    let text = if rule.is_empty() {
        "(version 1)\n".to_owned()
    } else {
        format!(
            "(version 1)\n(rule \"r\" {} (constraint {rule}))\n",
            scope(at)
        )
    };
    std::fs::write(src.join("ryu_demo.kicad_dru"), text).unwrap();
    if at == "project" {
        let p = src.join("ryu_demo.kicad_pro");
        let text = std::fs::read_to_string(&p).unwrap();
        let usb = r#""name": "USB", "clearance": 0.2"#;
        assert!(text.contains(usb));
        std::fs::write(&p, text.replace(usb, r#""name": "USB", "clearance": 0.3"#)).unwrap();
    }
    ryueda::server::init(&root, None, false).unwrap();
    let mut s = ryueda::session::Session::open(&root).unwrap();
    let ask = request::Ask {
        path: src.join("ryu_demo.kicad_pro"),
        ..Default::default()
    };
    let a = request::design(&mut s, &ask, None, &Job::default())
        .map_err(|e| serde_json::to_string(&e).unwrap())?;
    let mut said: Vec<String> = a["notes"]["list"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| &n["details"])
        .filter(|d| d["name"] == "r" || d["by"][0] == "r")
        .map(|d| d["reason"].as_str().unwrap_or("").to_owned())
        .collect();
    said.sort();
    said.dedup();
    let board = s.project().boards.values().next().unwrap();
    let c = ryueda::board::drc::check(s.project(), board).unwrap();
    let mut found = BTreeMap::new();
    for f in &c.findings {
        *found
            .entry(serde_json::json!(f.code).as_str().unwrap().to_owned())
            .or_insert(0) += 1;
    }
    Ok((found, said))
}

/// The ryueda codes that say what KiCad's `check` does.
fn codes(check: &str) -> &'static [&'static str] {
    match check {
        "clearance" => &["drc_clearance"],
        "hole_clearance" => &["drc_hole_clearance"],
        "annular_width" => &["drc_annular_ring"],
        "drill_out_of_range" | "via_diameter" => &["drc_drill"],
        "track_width" => &["drc_track_width"],
        "courtyards_overlap" => &["drc_courtyard_overlap"],
        "silk_overlap" | "silk_over_copper" => &["silk_over_pad", "silk_over_via"],
        "diff_pair_uncoupled_length_too_long" => &["drc_pair_uncoupled"],
        "skew_out_of_range" => &["drc_pair_skew"],
        "length_out_of_range" => &["drc_length"],
        "too_many_vias" => &["route_via_count"],
        "items_not_allowed" => &["route_via_count", "route_layer"],
        "text_height" | "text_thickness" => &["silk_text_small"],
        "creepage" => &["drc_creepage"],
        _ => &[],
    }
}

fn counts(text: &str) -> BTreeMap<String, i64> {
    text.split_whitespace()
        .filter_map(|w| w.split_once('='))
        .map(|(k, v)| (k.to_owned(), v.parse().unwrap()))
        .collect()
}

fn table() -> PathBuf {
    here().join("tests/kicad/one-rule.txt")
}

/// Each row's text made again, and what is wrong with it.
fn judged(rows: &[&str]) -> Vec<(String, Vec<String>)> {
    let bare: BTreeMap<&str, _> = ["all", "project"]
        .into_iter()
        .map(|at| (at, imported(at, "").unwrap().0))
        .collect();
    rows.par_iter()
        .map(|row| {
            let of: Vec<&str> = row.split('|').map(str::trim).collect();
            let (at, rule, kicad) = (of[0], of[1], of[2]);
            let base = &bare[if at == "project" { at } else { "all" }];
            let mut wrong = Vec::new();
            let (mine, said) = match imported(at, rule) {
                Ok((found, said)) => {
                    let mine: BTreeMap<String, i64> = found
                        .keys()
                        .chain(base.keys())
                        .map(|c| {
                            let n = |m: &BTreeMap<String, i64>| m.get(c).copied().unwrap_or(0);
                            (c.clone(), n(&found) - n(base))
                        })
                        .filter(|(_, n)| *n != 0)
                        .collect();
                    (mine, said)
                }
                Err(e) => {
                    wrong.push(format!("{at} {rule}: the import is refused: {e}"));
                    return (row.to_string(), wrong);
                }
            };
            for (check, n) in counts(kicad) {
                let found = codes(&check)
                    .iter()
                    .any(|c| mine.get(*c).is_some_and(|n| *n > 0));
                if n > 0 && !found && said.is_empty() {
                    wrong.push(format!(
                        "{at} {rule}: KiCad finds {n} {check}; ryueda finds none and says nothing"
                    ));
                }
            }
            let mine: Vec<String> = mine.iter().map(|(k, v)| format!("{k}={v}")).collect();
            let row = format!(
                "{at} | {rule} | {kicad} | {} | {}",
                mine.join(" "),
                said.join(" ")
            );
            (row.trim_end().to_owned(), wrong)
        })
        .collect()
}

fn holds(pick: impl Fn(&str) -> bool) {
    let text = std::fs::read_to_string(table()).unwrap();
    let rows: Vec<&str> = text
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#') && pick(l))
        .collect();
    assert!(rows.len() > 10, "{} rows", rows.len());
    let got = judged(&rows);
    let wrong: Vec<&String> = got.iter().flat_map(|(_, w)| w).collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
    if std::env::var_os("UPDATE_MANIFEST").is_some() {
        let mut new = text.clone();
        for (was, (now, _)) in rows.iter().zip(&got) {
            new = new.replace(&format!("\n{was}\n"), &format!("\n{now}\n"));
        }
        std::fs::write(table(), new).unwrap();
        return;
    }
    let moved: Vec<(&&str, &String)> = rows
        .iter()
        .zip(got.iter().map(|(r, _)| r))
        .filter(|(a, b)| **a != b.as_str())
        .collect();
    assert!(moved.is_empty(), "{moved:#?}");
}

/// The rules that once stopped an import or were lost without a word.
#[test]
fn a_rule_stops_no_import_and_is_not_lost() {
    holds(|l| {
        [
            "min 0mm",
            "min -",
            "hole_size (min 0.5mm)",
            "annular_width (min 0.25mm)",
        ]
        .iter()
        .any(|k| l.contains(k))
            && (l.starts_with("all") || l.starts_with("project"))
    });
}

/// Every row of the table.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "about 400 imports: minutes in a debug build"
)]
fn every_rule_alone_is_held_or_named() {
    holds(|_| true);
}
