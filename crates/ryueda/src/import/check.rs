//! `import check` (design 1145, ryueda 11.B): the project against its
//! source as the reader sees it, built in memory over the import's
//! baseline: the same pins on the same nets (by designator and pin
//! number, names aside), and no copper open or joined that the source has
//! whole.

use crate::error::Code;
use crate::fault::Fault;
use crate::netlist::Netlist;
use std::collections::{BTreeMap, BTreeSet};

/// A netlist as sets of `<designator>.<pin>`, one per net with pins.
pub type Pins = BTreeSet<BTreeSet<String>>;

/// A flattened netlist's nets as [`Pins`]; occurrences with no designator
/// are left out (nothing to compare them by).
pub fn pins_of(n: &Netlist) -> Pins {
    n.nets
        .iter()
        .filter_map(|net| {
            let pins: BTreeSet<String> = net
                .members
                .iter()
                .filter_map(|&(o, p)| {
                    let occ = &n.occurrences[o];
                    Some(format!("{}.{}", occ.refdes.as_deref()?, occ.pins[p].number))
                })
                .collect();
            (!pins.is_empty()).then_some(pins)
        })
        .collect()
}

/// Each group of pins whose net-mates differ from the source's, by the
/// source's net: `import_netlist_differs` errors with `pins` (sorted),
/// `source` (the source net's pins) and `now` (the project's net of the
/// first of them, or null).
pub fn netlist_differs(src: &Pins, now: &Pins) -> Vec<Fault> {
    let of = |p: &Pins| -> BTreeMap<String, BTreeSet<String>> {
        p.iter()
            .flat_map(|net| net.iter().map(move |pin| (pin.clone(), net.clone())))
            .collect()
    };
    let (s, n) = (of(src), of(now));
    let mut out = Vec::new();
    for net in src {
        if now.contains(net) {
            continue;
        }
        let moved: Vec<&String> = net.iter().filter(|p| n.get(*p) != s.get(*p)).collect();
        if moved.is_empty() {
            continue;
        }
        out.push(
            Fault::error(
                Code::ImportNetlistDiffers,
                format!(
                    "{} {} on another net than the source's: {}",
                    moved.len(),
                    if moved.len() == 1 {
                        "pin is"
                    } else {
                        "pins are"
                    },
                    moved
                        .iter()
                        .map(|p| p.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            )
            .with("pins", &moved)
            .with("source", net)
            .with("now", n.get(moved[0])),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn nl(nets: &[&[&str]]) -> Pins {
        nets.iter()
            .map(|n| n.iter().map(|s| s.to_string()).collect())
            .collect()
    }

    #[test]
    fn nets_compare_as_sets_of_pins_names_aside() {
        let a = nl(&[&["R1.1", "R2.1"], &["R1.2", "C1.1"]]);
        let b = nl(&[&["C1.1", "R1.2"], &["R2.1", "R1.1"]]);
        assert!(netlist_differs(&a, &b).is_empty());
    }

    #[test]
    fn a_pin_moved_to_another_net_is_named() {
        let src = nl(&[&["R1.1", "R2.1"], &["R1.2", "C1.1"]]);
        let now = nl(&[&["R1.1"], &["R1.2", "C1.1", "R2.1"]]);
        let d = netlist_differs(&src, &now);
        assert_eq!(d.len(), 2, "{d:?}");
        assert!(d.iter().all(|f| f.error.code == Code::ImportNetlistDiffers));
        // By the source's nets in order: R1.2's net gained R2.1, and R1.1's
        // lost it, so both its pins' net-mates changed.
        assert_eq!(d[0].error.details["pins"], json!(["C1.1", "R1.2"]));
        assert_eq!(d[1].error.details["pins"], json!(["R1.1", "R2.1"]));
        assert_eq!(d[1].error.details["source"], json!(["R1.1", "R2.1"]));
    }

    #[test]
    fn a_pin_the_project_lost_is_on_no_net() {
        let src = nl(&[&["R1.1", "R2.1"]]);
        let now = nl(&[]);
        let d = netlist_differs(&src, &now);
        assert_eq!(d[0].error.details["pins"], json!(["R1.1", "R2.1"]));
        assert!(d[0].error.details["now"].is_null());
    }
}
