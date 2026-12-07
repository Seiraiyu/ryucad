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
