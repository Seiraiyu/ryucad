//! Altium projects (ryueda 11.D): the generator's projects read back,
//! the fixture project written (ignored, by hand), and the import model's
//! netlist against the source's.

#[path = "support/altium_project.rs"]
mod altium_project;

use altium_project::Spec;
use ryueda::import::model::{Design, Import, Key, To};
use std::collections::{BTreeMap, BTreeSet};

/// The design's flattened netlist: each net's pins as `designator.pin`,
/// by walking the instances from the root (a component's designator its
/// outermost instance's override, else its own).
pub fn netlist(m: &Import) -> BTreeSet<BTreeSet<String>> {
    let d = m.design.as_ref().expect("a design");
    let mut nets: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    walk(d, &d.root, &mut Vec::new(), &mut nets);
    nets.into_values().filter(|n| !n.is_empty()).collect()
}

fn resolve(d: &Design, path: &[(Key, Key)], to: &To) -> String {
    match to {
        To::Net(k) => format!(
            "{:?}/{}",
            path.iter().map(|p| &p.1.key).collect::<Vec<_>>(),
            k.key
        ),
        To::Rail(r) => format!("rail:{r}"),
        To::Nc => format!("nc:{}", path.len()),
        To::Port(p) => match path.split_last() {
            None => format!("root-port:{}", p.key),
            Some(((parent_block, inst), rest)) => {
                let i = &d.blocks[parent_block].instances[inst];
                match i.ports.get(p) {
                    Some(t) => resolve(d, rest, t),
                    None => format!("open:{}:{}", inst.key, p.key),
                }
            }
        },
    }
}

fn walk(
    d: &Design,
    block: &Key,
    path: &mut Vec<(Key, Key)>,
    nets: &mut BTreeMap<String, BTreeSet<String>>,
) {
    let b = &d.blocks[block];
    for (ck, c) in &b.components {
        let des = match path.first() {
            None => c.refdes.clone(),
            Some((rb, inst)) => {
                let mut key: Vec<Key> = path[1..].iter().map(|p| p.1.clone()).collect();
                key.push(ck.clone());
                d.blocks[rb].instances[inst]
                    .overrides
                    .get(&key)
                    .cloned()
                    .unwrap_or_else(|| c.refdes.clone())
            }
        };
        for (pin, to) in &c.pins {
            nets.entry(resolve(d, path, to))
                .or_default()
                .insert(format!("{des}.{pin}"));
        }
    }
    for (ik, i) in &b.instances {
        path.push((block.clone(), ik.clone()));
        walk(d, &i.of, path, nets);
        path.pop();
    }
}

#[test]
fn the_altium_generator_writes_what_the_reader_reads() {
    let dir = tempfile::tempdir().unwrap();
    let spec = Spec {
        channels: 2,
        parts: 3,
        scope: 2,
        board: true,
        value: "1k",
        track_mil: 10,
    };
    let (p, want) = altium_project::write(dir.path(), &spec);
    let (m, files) = ryueda::altium::project::read(&p, &ryu_session::job::Job::default()).unwrap();
    assert_eq!(files.len(), 4);
    assert_eq!(netlist(&m), want);
    let b = m.boards.values().next().unwrap();
    assert_eq!(b.placements.len(), 6, "every part placed");
    assert_eq!(b.vias.len(), 1);
    assert!(b.pours.values().any(|p| p.1.whole), "the plane");
    assert!(b.pours.values().any(|p| !p.1.whole), "the pour");
    assert_eq!(b.rules.clearance_nm, Some(152_400));
    let lf = m.library.footprints.values().next().unwrap();
    assert_eq!(lf.models.len(), 1, "the embedded model");
    let codes: BTreeSet<String> = m
        .notes
        .iter()
        .map(|n| format!("{:?}", n.0.error.code))
        .collect();
    for bad in ["ImportDropped", "ImportRuleDropped", "ImportSymbolDiffers"] {
        assert!(!codes.contains(bad), "{bad}: {:?}", m.notes);
    }
    // The same spec gives the same bytes.
    let dir2 = tempfile::tempdir().unwrap();
    altium_project::write(dir2.path(), &spec);
    for f in ["gen.PrjPcb", "top.SchDoc", "chan.SchDoc", "gen.PcbDoc"] {
        assert_eq!(
            std::fs::read(dir.path().join(f)).unwrap(),
            std::fs::read(dir2.path().join(f)).unwrap(),
            "{f}"
        );
    }
}

/// The fixture project's spec: two channels of three resistors, the
/// board (`tests/data/altium/project`, written by `write_the_fixture`).
pub const FIXTURE: Spec = Spec {
    channels: 2,
    parts: 3,
    scope: 2,
    board: true,
    value: "1k",
    track_mil: 10,
};

/// Writes `tests/data/altium/project` from the generator (run by hand
/// after a deliberate change to the generator, then review the diff):
/// `cargo test -p ryueda --test import_altium write_the_fixture -- --ignored`.
#[test]
#[ignore]
fn write_the_fixture() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/altium/project");
    altium_project::write(&dir, &FIXTURE);
}

#[test]
fn the_fixture_is_the_generators() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/altium/project");
    let tmp = tempfile::tempdir().unwrap();
    altium_project::write(tmp.path(), &FIXTURE);
    for f in ["gen.PrjPcb", "top.SchDoc", "chan.SchDoc", "gen.PcbDoc"] {
        assert_eq!(
            std::fs::read(dir.join(f)).unwrap(),
            std::fs::read(tmp.path().join(f)).unwrap(),
            "{f}: run write_the_fixture and review the diff"
        );
    }
}
