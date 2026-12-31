//! KiCad's custom rules one at a time (ryueda 16.J, the review of #2386):
//! each of `tests/kicad/one-rule.txt`'s is the only one of the committed
//! project, whose board is imported and checked. No rule stops an import,
//! and what KiCad finds by a rule ryueda finds too, or its import names the
//! rule as not held.
//!
//! The table's `kicad` column is kicad-cli 9.0.8's (`pcb drc
//! --severity-all --all-track-errors`, image `kicad/kicad:9.0.8`): what it
//! finds beyond the board with no rule. `project-minimums.txt` holds the
//! project's own minimums the same way (#2506). The last two are ryueda's findings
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
/// whole board on a project whose class USB asks 0.3 mm of its own, as
/// `class` is in the table of the project's minimums.
fn scope(name: &str) -> &'static str {
    match name {
        "all" | "project" | "micro" => "",
        "class" => r#"(condition "A.NetClass == 'USB'")"#,
        "inner" => "(layer inner)",
        "outer" => "(layer outer)",
        "pair" => r#"(condition "A.NetClass == 'USB' && A.inDiffPair('*')")"#,
        "class-inner" => r#"(layer inner) (condition "A.NetClass == 'USB'")"#,
        "class-outer" => r#"(layer outer) (condition "A.NetClass == 'USB'")"#,
        "net" => r#"(condition "A.NetName == 'GND'")"#,
        "area" => r#"(condition "A.intersectsArea('nothing here')")"#,
        "part" => r#"(condition "A.intersectsCourtyard('U1')")"#,
        "two" => r#"(condition "A.NetName == 'SDA' && B.Type == 'Pad'")"#,
        s => panic!("no scope {s}"),
    }
}

/// An imported board's findings by code, the reasons of the notes that name
/// a rule, and whether one names the project's minimum.
type Imported = (BTreeMap<String, i64>, Vec<String>, bool);

/// The board with `rule` alone, or one of the project's minimums and the
/// rule beside it (`min_via_diameter 0.9 + track_width (min 0.1mm)`): its
/// findings by code, the reasons of the notes that name either, and whether
/// one names the minimum.
fn imported(at: &str, rule: &str) -> Result<Imported, String> {
    let dir = tempfile::tempdir().unwrap();
    let (src, root) = (dir.path().join("kicad"), dir.path().join("ryueda"));
    std::fs::create_dir_all(&src).unwrap();
    std::fs::create_dir_all(&root).unwrap();
    for f in std::fs::read_dir(here().join("tests/data/kicad/project")).unwrap() {
        let f = f.unwrap();
        std::fs::copy(f.path(), src.join(f.file_name())).unwrap();
    }
    let (minimum, rule) = match rule.starts_with("min_") {
        true => rule.split_once(" + ").unwrap_or((rule, "")),
        false => ("", rule),
    };
    let on = match (minimum, at) {
        ("", at) => scope(at),
        (_, "usb") => scope("class"),
        (_, "net" | "area" | "part" | "outer" | "pair") => scope(at),
        _ => "",
    };
    let text = if rule.is_empty() {
        "(version 1)\n".to_owned()
    } else {
        format!("(version 1)\n(rule \"r\" {on} (constraint {rule}))\n")
    };
    std::fs::write(src.join("ryu_demo.kicad_dru"), text).unwrap();
    let set = minimum.split_once(' ').map(|(k, v)| {
        let p = src.join("ryu_demo.kicad_pro");
        let mut pro: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        let rules = &mut pro["board"]["design_settings"]["rules"];
        assert!(rules.is_object());
        rules[k] = serde_json::json!(v.parse::<f64>().unwrap());
        std::fs::write(&p, serde_json::to_string_pretty(&pro).unwrap()).unwrap();
        k
    });
    if at == "micro" {
        // The table's own way: every via through the whole board.
        let p = src.join("ryu_demo.kicad_pcb");
        let text = std::fs::read_to_string(&p).unwrap();
        let micro: Vec<String> = text
            .lines()
            .map(|l| match l.trim_start().starts_with("(via (at") {
                true => l
                    .replacen("(via ", "(via micro ", 1)
                    .replace("\"F.Cu\" \"B.Cu\"", "\"F.Cu\" \"In1.Cu\""),
                false => l.to_owned(),
            })
            .collect();
        std::fs::write(&p, micro.join("\n") + "\n").unwrap();
    }
    if at == "project" || (set.is_some() || rule.is_empty()) && at == "class" {
        let p = src.join("ryu_demo.kicad_pro");
        let text = std::fs::read_to_string(&p).unwrap();
        let mut pro: serde_json::Value = serde_json::from_str(&text).unwrap();
        let usb = &mut pro["net_settings"]["classes"][1];
        assert_eq!(usb["name"], "USB");
        usb["clearance"] = serde_json::json!(0.3);
        std::fs::write(&p, serde_json::to_string_pretty(&pro).unwrap()).unwrap();
    }
    if at == "pair" {
        // The pair's own width wider than its 0.3 mm tracks.
        let p = src.join("ryu_demo.kicad_pro");
        let text = std::fs::read_to_string(&p).unwrap();
        let mut pro: serde_json::Value = serde_json::from_str(&text).unwrap();
        pro["net_settings"]["classes"][1]["diff_pair_width"] = serde_json::json!(0.4);
        std::fs::write(&p, serde_json::to_string_pretty(&pro).unwrap()).unwrap();
    }
    ryueda::server::init(&root, None, false).unwrap();
    let mut s = ryueda::session::Session::open(&root).unwrap();
    let ask = request::Ask {
        path: src.join("ryu_demo.kicad_pro"),
        ..Default::default()
    };
    let a = request::design(&mut s, &ask, None, &Job::default())
        .map_err(|e| serde_json::to_string(&e).unwrap())?;
    let named = |d: &serde_json::Value, n: &str| {
        d["name"] == n || d["by"].as_array().is_some_and(|b| b.contains(&n.into()))
    };
    let notes = a["notes"]["list"].as_array().unwrap();
    let of_minimum = set.is_some_and(|n| notes.iter().any(|x| named(&x["details"], n)));
    let mut said: Vec<String> = notes
        .iter()
        .map(|n| &n["details"])
        .filter(|d| named(d, "r") || set.is_some_and(|n| named(d, n)))
        .map(|d| d["reason"].as_str().unwrap_or("").to_owned())
        .collect();
    said.sort();
    said.dedup();
    let board = s.project().boards.values().next().unwrap();
    if at == "pair" {
        // KiCad's DRC never judges the pair's own width, so it is lowered to
        // the tracks', or to the least the project asks, and said.
        let least = minimum.strip_prefix("min_track_width ").unwrap();
        let taken = ((least.parse::<f64>().unwrap() * 1e6).round() as i64).max(300_000);
        let lowered = notes.iter().map(|n| &n["details"]).any(|d| {
            d["constraint"] == "diff_pair_width"
                && d["reason"] == "narrower_tracks"
                && d["class"] == "USB"
                && d["kicad_nm"] == 400_000
                && d["taken_nm"] == taken
        });
        assert!(lowered, "{rule}: {notes:?}");
    }
    if let ("", Some(mm)) = (rule, minimum.strip_prefix("min_track_width ")) {
        // No new track, a pair's either, is one the board's DRC refuses.
        let least = (mm.parse::<f64>().unwrap() * 1e6).round() as i64;
        let of = board.rules.as_ref().unwrap().item.as_ref().unwrap();
        let sets = std::iter::once(&of.defaults).chain(of.classes.values());
        for w in sets.flat_map(|r| [r.track_width_nm, r.pair.and_then(|p| p.width_nm)]) {
            assert!(w.is_none_or(|w| w >= least), "{minimum}: {w:?}");
        }
    }
    let c = ryueda::board::drc::check(s.project(), board).unwrap();
    let mut found = BTreeMap::new();
    for f in &c.findings {
        *found
            .entry(serde_json::json!(f.code).as_str().unwrap().to_owned())
            .or_insert(0) += 1;
    }
    Ok((found, said, of_minimum))
}

/// The ryueda codes that say what KiCad's `check` does.
fn codes(check: &str) -> &'static [&'static str] {
    match check {
        "clearance" => &["drc_clearance"],
        "hole_clearance" => &["drc_hole_clearance"],
        "annular_width" => &["drc_annular_ring"],
        "drill_out_of_range" | "microvia_drill_out_of_range" | "via_diameter" => &["drc_drill"],
        "hole_to_hole" => &["drc_hole_spacing"],
        "copper_edge_clearance" => &["drc_edge_clearance"],
        "diff_pair_gap_out_of_range" => &["drc_pair_gap"],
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

fn table(name: &str) -> PathBuf {
    here().join("tests/kicad").join(name)
}

/// Each row's text made again, and what is wrong with it.
fn judged(rows: &[&str]) -> Vec<(String, Vec<String>)> {
    let bare: BTreeMap<&str, _> = ["all", "project", "class", "micro"]
        .into_iter()
        .map(|at| (at, imported(at, "").unwrap().0))
        .collect();
    // A finding count beyond `base`'s.
    let beyond = |found: &BTreeMap<String, i64>, base: &BTreeMap<String, i64>| {
        (found.keys().chain(base.keys()))
            .map(|c| {
                let n = |m: &BTreeMap<String, i64>| m.get(c).copied().unwrap_or(0);
                (c.clone(), n(found) - n(base))
            })
            .filter(|(_, n)| *n != 0)
            .collect::<BTreeMap<String, i64>>()
    };
    rows.par_iter()
        .map(|row| {
            let of: Vec<&str> = row.split('|').map(str::trim).collect();
            let (at, rule, kicad) = (of[0], of[1], of[2]);
            let base = &bare[match at {
                "project" | "micro" => at,
                "class" if rule.starts_with("min_") => at,
                _ => "all",
            }];
            let mut wrong = Vec::new();
            let (mine, (said, named)) = match imported(at, rule) {
                Ok((found, said, named)) => (beyond(&found, base), (said, named)),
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
            // A rule beside a minimum takes away no more of what the minimum
            // alone finds than it does in KiCad, or the minimum is named: a
            // note on the rule says nothing of the minimum (#2601's review).
            if let Some((minimum, _)) = rule.split_once(" + ")
                && !named
            {
                let on = if at == "class" || at == "micro" { at } else { "all" };
                let alone = beyond(&imported(on, minimum).unwrap().0, base);
                for (check, n) in counts(kicad) {
                    for c in codes(&check) {
                        let of = |m: &BTreeMap<String, i64>| m.get(*c).copied().unwrap_or(0);
                        if of(&mine) < of(&alone).min(n) {
                            wrong.push(format!(
                                "{at} {rule}: KiCad finds {n} {check} and ryueda {} {c}, {} by the minimum alone, which nothing names",
                                of(&mine),
                                of(&alone)
                            ));
                        }
                    }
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

fn holds(name: &str, pick: impl Fn(&str) -> bool) {
    let text = std::fs::read_to_string(table(name)).unwrap();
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
        std::fs::write(table(name), new).unwrap();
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
    holds("one-rule.txt", |l| {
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
    holds("one-rule.txt", |_| true);
}

/// A project's own minimums, stricter and looser than ryueda's preset, alone
/// and beside a custom rule for the same limit, which stands over them
/// (#2506). The strictest of each alone runs in a debug build too.
#[test]
fn a_projects_minimum_is_held_or_named() {
    holds("project-minimums.txt", |l| {
        !cfg!(debug_assertions)
            || std::env::var_os("UPDATE_MANIFEST").is_some()
            || [
                "pair | ",
                "all | min_through_hole_diameter 0.5 |",
                "all | min_via_diameter 0.9 |",
                "all | min_via_annular_width 0.25 |",
                "all | min_track_width 0.5 |",
                "usb | min_hole_to_hole 3 + hole_to_hole (min 0.1mm) |",
                "usb | min_hole_to_hole 3 + hole_to_hole (min 3mm) |",
                "usb | min_via_diameter 0.9 + via_diameter (min 0.2mm) |",
                "net | min_via_diameter 0.9 + via_diameter (min 0.2mm) |",
                "net | min_hole_to_hole 3 + hole_to_hole (min 3mm) |",
                "outer | min_via_annular_width 0.25 + annular_width (min 0.25mm) |",
                "area | min_through_hole_diameter 0.5 + hole_size (min 0.1mm) |",
            ]
            .iter()
            .any(|k| l.starts_with(k))
    });
}
