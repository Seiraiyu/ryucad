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
