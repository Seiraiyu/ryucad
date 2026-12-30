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
