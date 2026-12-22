//! Board components no schematic part is, made parts of the design's root
//! (design 1145's board-only imports): shared by Altium boards whose
//! schematic lacks a part (11.D) and IPC-2581 boards, which have no
//! schematic at all (11.E).

use super::model::{Component, Design, Key, LibCompSpec, Library, Net, Note, To};
use crate::error::Code;
use std::collections::{BTreeMap, BTreeSet};

/// A board component no schematic part is.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    /// The board's own id for it (Altium's `UNIQUEID`, IPC-2581's
    /// designator): its component key is `board:<uid>`.
    pub uid: String,
    pub refdes: String,
    pub value: String,
    /// Its footprint's key in the import's library, and its name.
    pub footprint: String,
    pub footprint_name: String,
    /// Its footprint's pad numbers: the generated symbol's pins.
    pub numbers: Vec<String>,
    /// Each pad number's net name, as the board names it.
    pub nets: BTreeMap<String, String>,
}

/// A design of one empty root block named for the board, for a source
/// with no schematic.
pub fn empty_design(name: &str) -> Design {
    let root = Key::new("block", "/");
    Design {
        name: name.to_owned(),
        root: root.clone(),
        blocks: BTreeMap::from([(
            root,
            super::model::Block {
                name: name.to_owned(),
                ..Default::default()
            },
        )]),
        rails: BTreeSet::new(),
        classes: BTreeMap::new(),
        harnesses: Default::default(),
    }
}

/// `parts` made parts of the design's root: each a component of a
/// generated symbol (a box, a pin per pad number, as 11.A's), its library
/// component of its footprint, its pins on the board's nets (a rail's
/// when the design has one of the name, else the root's net of the name,
/// made when missing). A designator ryueda doesn't take is `U?`. The
/// occurrence each part takes, in order; one note when there are any.
pub fn add(
    parts: &[Part],
    design: &mut Design,
    library: &mut Library,
    source: &str,
    notes: &mut Vec<Note>,
) -> Vec<Vec<Key>> {
    let root = design.root.clone();
    let rails = design.rails.clone();
    let mut out = Vec::with_capacity(parts.len());
    for p in parts {
        let sk = p.footprint.clone();
        library.symbols.entry(sk.clone()).or_insert_with(|| {
            crate::kicad::board::generated_symbol(&p.footprint_name, &p.numbers)
        });
        let props = vec![
            ("Reference".to_owned(), p.refdes.clone()),
            ("Value".to_owned(), p.value.clone()),
        ];
        let placeholder = crate::id::Id::parse("x", "placeholder").expect("an ID");
        let fields = crate::kicad::import::component(
            &props,
            crate::libcomp::LibRef::local(placeholder),
            Vec::new(),
        );
        library.components.entry(sk.clone()).or_insert(LibCompSpec {
            symbol: sk.clone(),
            footprints: vec![p.footprint.clone()],
            fields,
        });
        let block = design.blocks.get_mut(&root).expect("the root");
        let mut pins = BTreeMap::new();
        for (number, name) in &p.nets {
            let up = name.to_uppercase();
            let to = if rails.contains(&up) {
                To::Rail(up)
            } else if let Some((k, _)) = block
                .nets
                .iter()
                .find(|(_, x)| x.name.eq_ignore_ascii_case(name))
            {
                To::Net(k.clone())
            } else {
                let k = Key::new("net", format!("/:board:{up}"));
                block.nets.entry(k.clone()).or_insert(Net {
                    name: crate::kicad::names::sanitize(&up),
                    ..Default::default()
                });
                To::Net(k)
            };
            pins.insert(number.clone(), to);
        }
        let refdes = if crate::conn::refdes_ok(&p.refdes) {
            p.refdes.clone()
        } else {
            "U?".into()
        };
        let ck = Key::new("component", format!("board:{}", p.uid));
        block.components.insert(
            ck.clone(),
            Component {
                of: sk,
                refdes,
                footprint: Some(p.footprint.clone()),
                value: Some(p.value.clone()).filter(|v| !v.is_empty()),
                parameters: BTreeMap::new(),
                tags: Default::default(),
                pins,
            },
        );
        out.push(vec![ck]);
    }
    if !out.is_empty() {
        notes.push(
            Note::warning(
                Code::ImportDropped,
                source,
                "board-only parts",
                &format!(
                    "{} board parts with no schematic part: parts of the root with generated symbols",
                    out.len()
                ),
            )
            .with("reason", "generated_symbol")
            .with("count", out.len()),
        );
        if let Some(b) = design.blocks.get_mut(&root) {
            crate::kicad::names::unique(source, b, notes);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(uid: &str, refdes: &str, nets: &[(&str, &str)]) -> Part {
        Part {
            uid: uid.into(),
            refdes: refdes.into(),
            value: "10k".into(),
            footprint: "R0603".into(),
            footprint_name: "R0603".into(),
            numbers: vec!["1".into(), "2".into()],
            nets: nets
                .iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect(),
        }
    }

    #[test]
    fn parts_share_nets_by_name_and_rails_by_theirs() {
        let mut d = empty_design("board");
        d.rails.insert("GND".into());
        let mut lib = Library::default();
        let mut notes = Vec::new();
        let parts = [
            part("R1", "R1", &[("1", "sig"), ("2", "gnd")]),
            part("R2", "R2", &[("1", "SIG")]),
            part("X", "1bad", &[]),
        ];
        let occ = add(&parts, &mut d, &mut lib, "b.xml", &mut notes);
        assert_eq!(occ.len(), 3);
        assert_eq!(occ[0], [Key::new("component", "board:R1")]);
        let root = &d.blocks[&d.root];
        assert_eq!(root.nets.len(), 1);
        let r1 = &root.components[&occ[0][0]];
        let r2 = &root.components[&occ[1][0]];
        assert_eq!(r1.pins["1"], r2.pins["1"]);
        assert_eq!(r1.pins["2"], To::Rail("GND".into()));
        assert_eq!(root.components[&occ[2][0]].refdes, "U?");
        assert_eq!(lib.symbols.len(), 1);
        assert_eq!(lib.components["R0603"].footprints, ["R0603"]);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].0.error.details["count"], 3);
    }
}
