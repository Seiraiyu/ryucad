//! Cadence designs (ryueda 11.E): IPC-2581 boards and Capture's EDIF read
//! back from this repository's own writers, and the hand-written
//! fixtures' shapes.

#[path = "support/edif_gen.rs"]
mod edif_gen;
#[path = "support/ipc_gen.rs"]
mod ipc_gen;
#[path = "support/netlist.rs"]
mod netlist;

use netlist::netlist;
use ryu_session::job::Job;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::Path;

/// Nets of two or more pins (a board's single-pin nets aren't read as
/// nets).
fn joined(n: BTreeSet<BTreeSet<String>>) -> BTreeSet<BTreeSet<String>> {
    n.into_iter().filter(|x| x.len() > 1).collect()
}

#[test]
fn the_generators_write_what_the_readers_read() {
    let dir = tempfile::tempdir().unwrap();
    for (parts, layers, seed) in [(12, 4, 7), (30, 2, 1), (3, 2, 99)] {
        let (xml, want) = ipc_gen::write(
            dir.path(),
            &ipc_gen::Spec {
                parts,
                layers,
                seed,
            },
        );
        let (m, files) = ryueda::ipc2581::read(&xml, &Job::default()).unwrap();
        assert_eq!(
            joined(netlist(&m)),
            joined(want),
            "ipc {parts} {layers} {seed}"
        );
        assert_eq!(files.len(), 1);
        let b = m.boards.values().next().unwrap();
        assert_eq!(b.placements.len(), parts);
        assert!(!b.tracks.is_empty());
    }
    for (pages, resistors, split) in [(2, 6, true), (1, 3, false), (4, 25, true)] {
        let (edf, want) = edif_gen::write(
            dir.path(),
            &edif_gen::Spec {
                pages,
                resistors,
                split,
            },
        );
        let (m, _) = ryueda::edif::read(&edf, &Job::default()).unwrap();
        assert_eq!(
            joined(netlist(&m)),
            joined(want),
            "edif {pages} {resistors} {split}"
        );
        let d = m.design.as_ref().unwrap();
        let sheets = d.blocks[&d.root].drawing.as_ref().unwrap().sheets.len();
        assert_eq!(sheets, pages);
    }
}

#[test]
fn the_hand_written_fixtures_read_as_they_say() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data");
    let (m, _) =
        ryueda::ipc2581::read(&data.join("ipc2581/allegro-small.xml"), &Job::default()).unwrap();
    let want: BTreeSet<BTreeSet<String>> = [
        vec!["J1.1", "R1.1", "R3.1"],
        vec!["J1.2", "R1.2", "R2.2"],
        vec!["R2.1", "R3.2"],
    ]
    .into_iter()
    .map(|n| n.into_iter().map(String::from).collect())
    .collect();
    assert_eq!(joined(netlist(&m)), want);
    let b = m.boards.values().next().unwrap();
    assert_eq!(
        (
            b.placements.len(),
            b.vias.len(),
            b.pours.len(),
            b.holes.len()
        ),
        (4, 3, 1, 1)
    );
    let (m, _) = ryueda::edif::read(&data.join("edif/capture-small.edf"), &Job::default()).unwrap();
    assert!(
        joined(netlist(&m))
            .iter()
            .any(|n| n.contains("R1.2") && n.contains("C1.1"))
    );
    let (m, _) = ryueda::edif::read_with_board(
        &data.join("edif/capture-small.edf"),
        &data.join("ipc2581/capture-small.xml"),
        &Job::default(),
    )
    .unwrap();
    assert_eq!(m.boards.values().next().unwrap().placements.len(), 5);
    assert!(
        m.notes
            .iter()
            .all(|n| n.0.error.code != ryueda::error::Code::ImportJoinMissing)
    );
}

/// A cancelled job stops each Cadence reader at its first check, with
/// `cancelled` (ryueda 11.E): an IPC-2581 board, an EDIF design, and an
/// EDIF design with its board.
#[test]
fn a_cancelled_job_stops_each_cadence_reader() {
    use ryu_session::job::Job;
    let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data");
    let xml = data.join("ipc2581/allegro-small.xml");
    let edf = data.join("edif/capture-small.edf");
    let pcb = data.join("ipc2581/capture-small.xml");
    let code = |r: ryueda::error::Result<_>| {
        r.map(|_: (ryueda::import::model::Import, _)| ())
            .unwrap_err()
            .code
    };
    assert_eq!(
        code(ryueda::ipc2581::read(&xml, &Job::cancelled_at(1))),
        ryueda::error::Code::Cancelled
    );
    assert_eq!(
        code(ryueda::edif::read(&edf, &Job::cancelled_at(1))),
        ryueda::error::Code::Cancelled
    );
    assert_eq!(
        code(ryueda::edif::read_with_board(
            &edf,
            &pcb,
            &Job::cancelled_at(1)
        )),
        ryueda::error::Code::Cancelled
    );
    // Uncancelled, each reads.
    assert!(ryueda::ipc2581::read(&xml, &Job::default()).is_ok());
    assert!(ryueda::edif::read_with_board(&edf, &pcb, &Job::default()).is_ok());
}

/// allegro-small.xml with its GND via at (0.6, 0.75) written on no net,
/// as Zuken T4 writes its placed stacks (#1520), and `extra` copper added
/// on the top layer.
fn netless_gnd_via(extra: &str) -> (ryueda::import::model::Import, tempfile::TempDir) {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/ipc2581");
    let text = std::fs::read_to_string(data.join("allegro-small.xml")).unwrap();
    let via = r#"<Set net="GND" testPoint="false" plate="true" padUsage="VIA" geometry="VIA"><Pad padstackDefRef="VIA"><Location x="0.600" y="0.750"/>"#;
    assert_eq!(text.matches(via).count(), 2);
    let netless = via.replace(r#"<Set net="GND" "#, "<Set ");
    let top = r#"<LayerFeature layerRef="TOP">"#;
    let text = text
        .replace(via, &netless)
        .replacen(top, &format!("{top}\n{extra}"), 1);
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("netless.xml");
    std::fs::write(&file, text).unwrap();
    let (m, _) = ryueda::ipc2581::read(&file, &Job::default()).unwrap();
    (m, dir)
}

/// The vias at (0.6, 0.75) inch, and the vias' inferred-net notes' count.
fn gnd_via(m: &ryueda::import::model::Import) -> (usize, Vec<Value>) {
    let at = [15_240_000, 19_050_000];
    let b = m.boards.values().next().unwrap();
    let n = b.vias.values().filter(|(_, v)| v.at == at).count();
    let notes = m
        .notes
        .iter()
        .filter(|n| n.0.error.code == ryueda::error::Code::ImportViaNetInferred)
        .map(|n| n.0.error.details["count"].clone())
        .collect();
    (n, notes)
}

/// A via the file leaves on no net takes the one net whose copper touches
/// it: GND's track on top and GND's pour on the bottom (#1520).
#[test]
fn a_netless_via_takes_the_one_net_it_touches() {
    let (m, _dir) = netless_gnd_via("");
    assert_eq!(gnd_via(&m), (1, vec![json!(1)]));
    let b = m.boards.values().next().unwrap();
    assert_eq!(b.vias.len(), 3);
    // On GND's net, as the GND pour is.
    let (via_net, _) = b
        .vias
        .values()
        .find(|(_, v)| v.at == [15_240_000, 19_050_000])
        .unwrap();
    let (pour_net, _) = b.pours.values().next().unwrap();
    assert_eq!(via_net, pour_net);
}

/// A netless via that two nets' copper touches stays out (#1520): a SIG
/// track drawn through it beside GND's.
#[test]
fn a_netless_via_touching_two_nets_stays_out() {
    let sig = r#"<Set net="SIG"><Features><Location x="0.0" y="0.0"/><Polyline><PolyBegin x="0.600" y="0.750"/><PolyStepSegment x="0.700" y="0.750"/><LineDescRef id="ROUND_8"/></Polyline></Features></Set>"#;
    let (m, _dir) = netless_gnd_via(sig);
    assert_eq!(gnd_via(&m), (0, vec![]));
    assert_eq!(m.boards.values().next().unwrap().vias.len(), 2);
}

/// ryueda 16.J: a `LogicalNet`'s impedance spec is its net's target, and
/// a tolerance that isn't ryueda's own a rule on those nets; what can't be
/// taken is named.
#[test]
fn impedance_specs_are_the_nets_targets() {
    let dir = tempfile::tempdir().unwrap();
    let (xml, _) = ipc_gen::write(
        dir.path(),
        &ipc_gen::Spec {
            parts: 8,
            layers: 4,
            seed: 7,
        },
    );
    let mut text = std::fs::read_to_string(&xml).unwrap();
    text = text.replace(
        "<CadHeader units=\"MILLIMETER\"/>",
        "<CadHeader units=\"MILLIMETER\">\
         <Spec name=\"Z50\"><Impedance value=\"50.000000\" unit=\"OHMS\" tolPlus=\"10\" tolMinus=\"10\" tolPercent=\"true\"/></Spec>\
         <Spec name=\"Z60\"><Impedance value=\"60.4\" unit=\"OHMS\" tolPlus=\"5\" tolMinus=\"3\" tolPercent=\"true\"/></Spec>\
         <Spec name=\"D90\"><Impedance value=\"90\" unit=\"OHMS\"><EdgeCoupled structure=\"STRIPLINE\"/></Impedance></Spec>\
         </CadHeader>",
    );
    for (net, spec) in [("N0", "Z50"), ("N1", "Z60"), ("N2", "D90")] {
        text = text.replace(
            &format!("<LogicalNet name=\"{net}\">"),
            &format!("<LogicalNet name=\"{net}\"><SpecRef id=\"{spec}\"/>"),
        );
    }
    std::fs::write(&xml, text).unwrap();
    let (m, _) = ryueda::ipc2581::read(&xml, &Job::default()).unwrap();
    let d = m.design.as_ref().unwrap();
    let target = |name: &str| {
        d.blocks[&d.root]
            .nets
            .values()
            .find(|n| n.name == name)
            .unwrap()
            .impedance
            .clone()
    };
    assert_eq!(target("N0").as_deref(), Some("50 Ohm"));
    assert_eq!(target("N1").as_deref(), Some("60.4 Ohm"));
    assert_eq!((target("N2"), target("N3")), (None, None));
    let b = m.boards.values().next().unwrap();
    // 10 % is ryueda's own; the wider side of the other's.
    assert_eq!(b.scoped.len(), 1, "{:?}", b.scoped);
    let r = &b.scoped["ipc2581-impedance-50000ppm"];
    assert_eq!(r.rule.set.impedance_tolerance_ppm, Some(50_000));
    assert_eq!(r.nets.keys().collect::<Vec<_>>(), ["N1"]);
    let reasons: BTreeSet<String> = m
        .notes
        .iter()
        .filter(|n| n.0.error.details["constraint"] == "impedance")
        .filter_map(|n| n.0.error.details["reason"].as_str().map(str::to_owned))
        .collect();
    assert_eq!(reasons, ["one_sided".to_owned(), "pair".to_owned()].into());

    // Imported, the board's rules answer with the nets' targets.
    let root = dir.path().join("p");
    std::fs::create_dir_all(&root).unwrap();
    let run = |args: &[&str]| -> Value {
        let out = assert_cmd::Command::cargo_bin("ryueda")
            .unwrap()
            .current_dir(&root)
            .env("RYUEDA_NO_DAEMON", "1")
            .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
            .args(args)
            .output()
            .unwrap();
        serde_json::from_slice(&out.stdout).unwrap()
    };
    assert_eq!(run(&["init"])["ok"], true);
    let v = run(&["import", "design", xml.to_str().unwrap()]);
    assert_eq!(v["ok"], true, "{v}");
    let board = v["result"]["boards"][0].as_str().unwrap();
    for (net, mohm) in [("n0", 50_000), ("n1", 60_400)] {
        let z = run(&["board", "impedance", board, "--net", net]);
        assert_eq!(z["ok"], true, "{z}");
        assert!(z.to_string().contains(&mohm.to_string()), "{z}");
    }
}

/// ryueda 16.J: a plane drawn as negative artwork comes in with no copper
/// (#2477), so on a board with targets `drc_reference_void` is turned off
/// and the import says so first. A plane whose areas are its copper is one
/// whatever its polarity says (testcase5), and a board with no target
/// keeps the check.
#[test]
fn a_negative_plane_with_no_copper_turns_the_reference_check_off() {
    use ryueda::board::rules::Level;
    let dir = tempfile::tempdir().unwrap();
    let (xml, _) = ipc_gen::write(
        dir.path(),
        &ipc_gen::Spec {
            parts: 8,
            layers: 4,
            seed: 7,
        },
    );
    let plain = std::fs::read_to_string(&xml).unwrap();
    // The generator pours BOTTOM and draws nothing on the inner layer GND.
    let import = |negative: &str, target: bool| {
        let mut text = plain.clone();
        for side in ["INTERNAL", "BOTTOM"] {
            text = text.replace(
                &format!(
                    "<Layer name=\"{negative}\" layerFunction=\"CONDUCTOR\" side=\"{side}\" polarity=\"POSITIVE\"/>"
                ),
                &format!(
                    "<Layer name=\"{negative}\" layerFunction=\"PLANE\" side=\"{side}\" polarity=\"NEGATIVE\"/>"
                ),
            );
        }
        assert_ne!(text, plain);
        if target {
            text = text
                .replace(
                    "<CadHeader units=\"MILLIMETER\"/>",
                    "<CadHeader units=\"MILLIMETER\"><Spec name=\"Z50\"><Impedance value=\"50\" unit=\"OHMS\"/></Spec></CadHeader>",
                )
                .replace(
                    "<LogicalNet name=\"N0\">",
                    "<LogicalNet name=\"N0\"><SpecRef id=\"Z50\"/>",
                );
        }
        std::fs::write(&xml, text).unwrap();
        ryueda::ipc2581::read(&xml, &Job::default()).unwrap().0
    };
    let m = import("GND", true);
    let b = m.boards.values().next().unwrap();
    assert_eq!(b.severity["drc_reference_void"], Level::Off);
    assert_eq!(b.checks_off, ["drc_reference_void"]);
    let first = &m.notes_json()["list"][0];
    assert_eq!(first["details"]["reason"], "checks_off", "{first}");
    assert_eq!(first["details"]["layers"], serde_json::json!(["GND"]));
    assert!(first["message"].as_str().unwrap().contains("#2477"));
    // `import check` goes on saying so, until the check is on again.
    let root = dir.path().join("p");
    std::fs::create_dir_all(&root).unwrap();
    let run = |args: &[&str]| -> Value {
        let out = assert_cmd::Command::cargo_bin("ryueda")
            .unwrap()
            .current_dir(&root)
            .env("RYUEDA_NO_DAEMON", "1")
            .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
            .args(args)
            .output()
            .unwrap();
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(v["ok"], true, "{args:?}: {v}");
        v["result"].clone()
    };
    run(&["init"]);
    let a = run(&["import", "design", xml.to_str().unwrap()]);
    let board = a["boards"][0].as_str().unwrap();
    let off = serde_json::json!(["drc_reference_void"]);
    assert_eq!(a["checks_off"][board], off);
    assert_eq!(run(&["import", "check"])["off"][board], off);
    run(&[
        "board",
        "rules",
        "severity",
        board,
        "drc_reference_void=error",
    ]);
    assert!(run(&["import", "check"]).get("off").is_none());
    for (negative, target) in [("BOTTOM", true), ("GND", false)] {
        let m = import(negative, target);
        let b = m.boards.values().next().unwrap();
        assert!(b.severity.is_empty(), "{negative} {target}");
        assert!(b.checks_off.is_empty(), "{negative} {target}");
    }
}

/// A track, its taper, a neck, a taper and a track again, as Zuken draws
/// a neck (#2118): SIG's way down from its via on the bottom, whose tracks
/// stop short of each other and are joined by the small areas alone.
/// Imported, it is one piece of copper with no gap, and updating writes
/// nothing.
#[test]
fn a_neck_joined_by_small_areas_is_one_piece_of_copper() {
    use ryueda::import::request;
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/ipc2581");
    let text = std::fs::read_to_string(data.join("allegro-small.xml")).unwrap();
    let whole = r#"<PolyBegin x="0.800" y="1.200"/><PolyStepSegment x="0.800" y="0.970"/><PolyStepSegment x="1.000" y="0.970"/>"#;
    assert_eq!(text.matches(whole).count(), 1);
    let line = |y0: &str, y1: &str, more: &str| {
        format!(r#"<PolyBegin x="0.800" y="{y0}"/><PolyStepSegment x="0.800" y="{y1}"/>{more}"#)
    };
    let end = r#"<LineDescRef id="ROUND_8"/></Polyline></Features></Set>"#;
    let set = r#"<Set net="SIG"><Features><Location x="0.0" y="0.0"/><Polyline>"#;
    let area = |y0: f64, w0: f64, y1: f64, w1: f64| {
        let (a, b, c, d) = (0.8 - w0, 0.8 + w0, 0.8 + w1, 0.8 - w1);
        format!(
            r#"<Set net="SIG"><Features><Contour><Polygon><PolyBegin x="{a:.4}" y="{y0}"/><PolyStepSegment x="{b:.4}" y="{y0}"/><PolyStepSegment x="{c:.4}" y="{y1}"/><PolyStepSegment x="{d:.4}" y="{y1}"/><PolyStepSegment x="{a:.4}" y="{y0}"/></Polygon></Contour></Features></Set>"#
        )
    };
    let neck = line("1.120", "1.060", "").replace("ROUND_8", "ROUND_5");
    let split = format!(
        "{}{end}{set}{neck}{}{}{}{set}{}",
        line("1.200", "1.150", ""),
        end.replace("ROUND_8", "ROUND_5"),
        area(1.150, 0.004, 1.120, 0.0025),
        area(1.060, 0.0025, 1.030, 0.004),
        line(
            "1.030",
            "0.970",
            r#"<PolyStepSegment x="1.000" y="0.970"/>"#
        ),
    );
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("necked.xml");
    let islands = |text: &str| {
        let (s, opens, drawn, _, root) = imported(&source, text);
        (s, opens, drawn, root)
    };
    let (_, before, plain, _r) = islands(&text);
    let (mut s, after, drawn, _r2) = islands(&text.replace(whole, &split));
    assert_eq!((after, drawn), (before, plain + 2));
    // Without the areas the neck is open at both ends.
    let gone = split
        .replace("<Contour>", "<!--")
        .replace("</Contour>", "-->");
    let (_, open, _, _r3) = islands(&text.replace(whole, &gone));
    assert!(open > before, "{open} {before}");
    let up = request::UpdateAsk {
        name: "necked".into(),
        ..Default::default()
    };
    std::fs::write(&source, text.replace(whole, &split)).unwrap();
    let at = s.project().revision.clone();
    let a = request::update(&mut s, &up, None, &Job::default()).unwrap();
    assert_eq!((&a["added"], &a["changed"]), (&json!([]), &json!([])));
    assert_eq!(s.project().revision, at);
}

/// `text` imported from `source` into a new project: the session, its
/// board's opens (their islands), its drawings and the import's answer.
fn imported(
    source: &Path,
    text: &str,
) -> (
    ryueda::session::Session,
    usize,
    usize,
    Value,
    tempfile::TempDir,
) {
    use ryueda::import::request;
    std::fs::write(source, text).unwrap();
    let root = tempfile::tempdir().unwrap();
    ryueda::server::init(root.path(), None, false).unwrap();
    let mut s = ryueda::session::Session::open(root.path()).unwrap();
    let ask = request::Ask {
        path: source.to_owned(),
        ..Default::default()
    };
    let a = request::design(&mut s, &ask, None, &Job::default()).unwrap();
    let b = s.project().boards.values().next().unwrap();
    let c = ryueda::board::drc::check(s.project(), b).unwrap();
    let opens: usize = c.conn.report.opens.iter().map(|o| o.islands.len()).sum();
    let drawn = b.drawings.len();
    (s, opens, drawn, a, root)
}

/// Small areas in the outline of their own net's pour, judged by its
/// fill, not that outline: one on filled copper adds none and is left out;
/// one over a void, here the clearance about J1's SIG pad, is copper the
/// board would lose, so it stays, and its net stays joined. One over a
/// void that lies on the pad itself would short the two, and one across
/// the thermal spokes of J1's GND pad would cut it off its net, a pour
/// keeping its clearance from a drawing: both are left out, each said.
#[test]
fn a_small_area_over_a_void_in_its_own_pour_is_kept() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/ipc2581");
    let text = std::fs::read_to_string(data.join("allegro-small.xml")).unwrap();
    let bottom = r#"<LayerFeature layerRef="BOTTOM">"#;
    let area = |[x, y, r, t]: [f64; 4]| {
        format!(
            r#"<Set net="GND"><Features><Contour><Polygon><PolyBegin x="{x}" y="{y}"/><PolyStepSegment x="{r}" y="{y}"/><PolyStepSegment x="{r}" y="{t}"/><PolyStepSegment x="{x}" y="{t}"/><PolyStepSegment x="{x}" y="{y}"/></Polygon></Contour></Features></Set>"#
        )
    };
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("poured.xml");
    // The notes' counts: in_pour, would_short, would_open, kept.
    let said = |a: &Value| {
        let count = |key: &str, of: &str| -> u64 {
            let notes = a["notes"]["list"].as_array().unwrap().iter();
            notes
                .map(|n| &n["details"])
                .filter(|d| d[key] == *of || d[key][0] == *of)
                .map(|d| d["count"].as_u64().unwrap())
                .sum()
        };
        [
            count("reason", "in_pour"),
            count("reason", "would_short"),
            count("reason", "would_open"),
            count("fields", "area.pour"),
        ]
    };
    let (_, opens, plain, _, _r) = imported(&source, &text);
    for (name, at, drawn, notes) in [
        ("on the fill", [0.3, 0.2, 0.35, 0.25], 0, [1, 0, 0, 0]),
        ("over a void", [1.49, 0.783, 1.5, 0.8], 1, [0, 0, 0, 1]),
        ("on SIG's pad", [1.49, 0.77, 1.5, 0.8], 0, [0, 1, 0, 0]),
        ("on the spokes", [1.6, 0.7, 1.65, 0.75], 0, [0, 0, 1, 0]),
    ] {
        let with = text.replacen(bottom, &format!("{bottom}{}", area(at)), 1);
        let (_, o, n, a, _r) = imported(&source, &with);
        assert_eq!(
            (o, n, said(&a)),
            (opens, plain + drawn, notes),
            "{name}: {a}"
        );
    }
}

/// allegro-small.xml with two inner layers and, when `blind`, a SIG via
/// from TOP to IS1: its preset then offers blind vias, said once; without
/// it the preset is the base one's (#2394).
#[test]
fn a_board_with_blind_vias_has_a_preset_that_offers_them() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/ipc2581");
    let text = std::fs::read_to_string(data.join("allegro-small.xml")).unwrap();
    let once = |text: String, at: &str, with: &str| {
        assert_eq!(text.matches(at).count(), 1, "{at}");
        text.replace(at, &format!("{with}{at}"))
    };
    let layer = |n: &str, f: &str| {
        format!(r#"<Layer name="{n}" layerFunction="{f}" side="INTERNAL" polarity="POSITIVE"/>"#)
    };
    let text = once(
        text,
        r#"<Layer name="BOTTOM""#,
        &[
            layer("IS1", "SIGNAL"),
            layer("D4", "DIELCORE"),
            layer("IS2", "SIGNAL"),
            layer("D6", "DIELCORE"),
        ]
        .concat(),
    );
    let text = once(
        text,
        r#"<Layer name="SS_TOP""#,
        r#"<Layer name="DRILL_T1" layerFunction="DRILL" side="ALL" polarity="POSITIVE"><Span fromLayer="TOP" toLayer="IS1"/></Layer>"#,
    );
    let stack = [("IS1", "0.0014", "CU"), ("D4", "0.01", "FR4"), ("IS2", "0.0014", "CU"), ("D6", "0.01", "FR4")]
        .iter()
        .enumerate()
        .map(|(k, (n, t, m))| format!(r#"<StackupLayer layerOrGroupRef="{n}" thickness="{t}" tolPlus="0.0" tolMinus="0.0" sequence="{}"><SpecRef id="SPEC_{m}"/></StackupLayer>"#, k + 3))
        .collect::<String>();
    let bottom = r#"<StackupLayer layerOrGroupRef="BOTTOM""#;
    let text = once(text, bottom, &stack).replace(
        r#"tolMinus="0.0" sequence="3"><SpecRef id="SPEC_CU"/></StackupLayer>
        </StackupGroup>"#,
        r#"tolMinus="0.0" sequence="7"><SpecRef id="SPEC_CU"/></StackupLayer>
        </StackupGroup>"#,
    );
    let pad = |l: &str| {
        format!(
            r#"<LayerFeature layerRef="{l}"><Set net="SIG" padUsage="VIA"><Pad padstackDefRef="VIA"><Location x="0.3" y="0.3"/><StandardPrimitiveRef id="CIRCLE_V"/></Pad></Set></LayerFeature>"#
        )
    };
    let via = format!(
        r#"{}{}<LayerFeature layerRef="DRILL_T1"><Set net="SIG"><Hole name="B1" diameter="0.008" platingStatus="VIA" plusTol="0.0" minusTol="0.0" x="0.3" y="0.3"/></Set></LayerFeature>"#,
        pad("TOP"),
        pad("IS1")
    );
    for blind in [true, false] {
        let text = if blind {
            once(text.clone(), r#"<LayerFeature layerRef="DRILL_1-2">"#, &via)
        } else {
            text.clone()
        };
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("blind.xml");
        std::fs::write(&file, text).unwrap();
        let (m, _) = ryueda::ipc2581::read(&file, &Job::default()).unwrap();
        let b = m.boards.values().next().unwrap();
        assert_eq!(b.vias.len(), 3 + usize::from(blind));
        assert_eq!(b.preset.blind_vias, blind);
        let said: Vec<Value> = m
            .notes
            .iter()
            .filter(|n| n.0.error.code == ryueda::error::Code::ImportBlindVias)
            .map(|n| n.0.error.details["count"].clone())
            .collect();
        assert_eq!(said, vec![json!(1); usize::from(blind)]);
    }
}
