//! The committed boards that have KiCad's own outputs in
//! `reference/<name>/` (`pos.csv`, `netlist.d356`) agree with them.

use std::path::Path;

use ryudfm::odb::{ReadOptions, read_path};
use ryudfm::testing::{compare_with_kicad, manifest};

#[test]
fn boards_agree_with_their_references() {
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus");
    let declared = manifest(&std::fs::read_to_string(corpus.join("manifest.txt")).unwrap());
    let mut compared = 0;
    for d in declared.iter().filter(|d| !d.pinned) {
        let r = corpus.join("reference").join(&d.name);
        if !r.is_dir() {
            continue;
        }
        let job = d
            .archive
            .as_ref()
            .map(|(a, _)| a)
            .or(d.folder.as_ref())
            .unwrap();
        let options = ReadOptions {
            step: d.step.clone(),
            ..ReadOptions::default()
        };
        let b = read_path(&corpus.join(job), &options).unwrap();
        let pos = std::fs::read_to_string(r.join("pos.csv")).unwrap();
        let d356 = std::fs::read_to_string(r.join("netlist.d356")).unwrap();
        let diff = compare_with_kicad(&b, &pos, &d356);
        assert!(diff.is_empty(), "{}:\n{}", d.name, diff.join("\n"));
        compared += 1;
    }
    assert!(compared >= 2);
}

/// The owner's minimal-clean drawn again in Altium (ryueda 11.D, design
/// 1145): ryudfm's reading of Altium's own ODB++ export of it
/// (`crates/ryueda/tests/data/altium/owner/minimal-clean/minimal-clean.tgz`)
/// as the text ryueda's `minimal_clean_matches_its_odb` compares its
/// import with: one line per net, `net <name> <designator>.<pin> …`
/// sorted, then one per copper layer, `layer <name> pads <n> tracks <n>
/// arcs <n> surfaces <n>`. `UPDATE_REFERENCE=1` writes
/// `minimal-clean.odb.txt` beside it; without, the committed text must be
/// what it would write. Neither crate depends on the other.
#[test]
fn minimal_clean_reference_for_ryueda() {
    use ryu_board::model::{FeatureKind, LayerKind};
    use std::collections::{BTreeMap, BTreeSet};
    let owner = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../ryueda/tests/data/altium/owner/minimal-clean");
    let b = read_path(&owner.join("minimal-clean.tgz"), &ReadOptions::default()).unwrap();
    let s = &b.steps[b.board_step];
    let mut nets: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for c in &s.components {
        for p in &c.pins {
            if let Some(n) = p.net {
                let name = s.nets[n as usize].name.as_str();
                if name != "$NONE$" {
                    nets.entry(name)
                        .or_default()
                        .insert(format!("{}.{}", c.refdes, p.name));
                }
            }
        }
    }
    let mut text = String::new();
    for (n, pins) in &nets {
        let pins: Vec<&str> = pins.iter().map(String::as_str).collect();
        text.push_str(&format!("net {n} {}\n", pins.join(" ")));
    }
    for (i, l) in b.layers.iter().enumerate() {
        if !matches!(
            l.kind,
            LayerKind::Signal | LayerKind::PowerGround | LayerKind::Mixed
        ) {
            continue;
        }
        let mut n = [0usize; 4];
        for f in s.layers[i].features() {
            match f.kind {
                FeatureKind::Pad { .. } => n[0] += 1,
                FeatureKind::Line { .. } => n[1] += 1,
                FeatureKind::Arc { .. } => n[2] += 1,
                FeatureKind::Surface { .. } => n[3] += 1,
                _ => {}
            }
        }
        text.push_str(&format!(
            "layer {} pads {} tracks {} arcs {} surfaces {}\n",
            l.name, n[0], n[1], n[2], n[3]
        ));
    }
    let path = owner.join("minimal-clean.odb.txt");
    if std::env::var("UPDATE_REFERENCE").is_ok_and(|v| v == "1") {
        std::fs::write(&path, &text).unwrap();
    }
    assert_eq!(
        std::fs::read_to_string(&path).unwrap_or_default(),
        text,
        "UPDATE_REFERENCE=1 cargo test -p ryudfm --test reference minimal_clean, and review"
    );
}
