//! The model parameters each device takes (ryueda 12.C). A device reads
//! the parameters it takes from its `ModelParams` and ignores the rest,
//! as SPICE does; a caller that wants to warn about a model card's
//! parameters no analysis reads (a vendor's `kf`, `af` or extras)
//! compares the card's names with these lists. The lists are the names
//! each device's reader asks for, every spelling SPICE accepts included
//! (`vaf` and `va`), with `level` and `tnom`, which every model kind
//! takes; this module's test reads the devices' sources to keep them so.

/// A diode's (`DiodeModel::new`).
const DIODE: &[&str] = &[
    "bv", "cj0", "cjo", "eg", "fc", "ibv", "is", "level", "m", "n", "rs", "tnom", "tt", "vj", "xti",
];

/// A Gummel-Poon BJT's (`BjtModel::new`), `npn` and `pnp` alike.
const BJT: &[&str] = &[
    "bf", "br", "ccs", "cjc", "cje", "cjs", "eg", "fc", "ik", "ikf", "ikr", "irb", "is", "isc",
    "ise", "itf", "level", "mc", "me", "mjc", "mje", "mjs", "ms", "nc", "ne", "nf", "nr", "pc",
    "pe", "ps", "ptf", "rb", "rbm", "rc", "re", "tf", "tnom", "tr", "va", "vaf", "var", "vb",
    "vjc", "vje", "vjs", "vtf", "xcjc", "xtb", "xtf", "xti",
];

/// A MOSFET's at level 1 (`MosModel::new`, `mos1`): the process
/// parameters and the junctions every level takes.
const MOS1: &[&str] = &[
    "cbd", "cbs", "cgbo", "cgdo", "cgso", "cj", "cjsw", "fc", "gamma", "is", "js", "kp", "lambda",
    "ld", "level", "mj", "mjsw", "nss", "nsub", "pb", "phi", "rd", "rs", "rsh", "tnom", "tox",
    "tpg", "u0", "vto",
];

/// Level 2's (`mos2`): level 1's and the short-channel terms.
const MOS2: &[&str] = &[
    "cbd", "cbs", "cgbo", "cgdo", "cgso", "cj", "cjsw", "delta", "fc", "gamma", "is", "js", "kp",
    "lambda", "ld", "level", "mj", "mjsw", "neff", "nfs", "nss", "nsub", "pb", "phi", "rd", "rs",
    "rsh", "tnom", "tox", "tpg", "u0", "ucrit", "uexp", "vmax", "vto", "xj",
];

/// Level 3's (`mos3`): its empirical terms, and no `lambda` (level 3
/// models channel-length modulation through `kappa`).
const MOS3: &[&str] = &[
    "cbd", "cbs", "cgbo", "cgdo", "cgso", "cj", "cjsw", "delta", "eta", "fc", "gamma", "is", "js",
    "kappa", "kp", "ld", "level", "mj", "mjsw", "nfs", "nss", "nsub", "pb", "phi", "rd", "rs",
    "rsh", "theta", "tnom", "tox", "tpg", "u0", "vmax", "vto", "xj",
];

/// A voltage-controlled switch's (`SwitchModel::read`).
const SW: &[&str] = &["level", "roff", "ron", "tnom", "vh", "vt"];

/// A current-controlled switch's.
const CSW: &[&str] = &["ih", "it", "level", "roff", "ron", "tnom"];

/// The parameters a model of `kind` (lower-case, as a `.model` card
/// names it: `d`, `npn`, `pnp`, `nmos`, `pmos`, `sw`, `csw`) takes at
/// `level` (a MOSFET's `level`, 1 to 3; ignored for the other kinds),
/// sorted. `None` for a kind or a MOSFET level the engine doesn't
/// simulate, which the engine refuses itself.
pub fn known(kind: &str, level: u32) -> Option<&'static [&'static str]> {
    Some(match (kind, level) {
        ("d", _) => DIODE,
        ("npn" | "pnp", _) => BJT,
        ("nmos" | "pmos", 1) => MOS1,
        ("nmos" | "pmos", 2) => MOS2,
        ("nmos" | "pmos", 3) => MOS3,
        ("sw", _) => SW,
        ("csw", _) => CSW,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// The quoted names `src` (before its tests) passes to the readers
    /// a device uses: `p("x"`, `get("x"`, `or("x"`, and each name of
    /// `p(&["x", "y"]`.
    fn read_names(src: &str) -> BTreeSet<String> {
        let src = src.split("#[cfg(test)]").next().unwrap_or(src);
        let mut names = BTreeSet::new();
        let quoted = |s: &str| -> Vec<String> {
            s.split('"').skip(1).step_by(2).map(str::to_owned).collect()
        };
        for open in ["p(\"", "get(\"", "or(\""] {
            for (at, _) in src.match_indices(open) {
                let rest = &src[at + open.len()..];
                if let Some(end) = rest.find('"') {
                    names.insert(rest[..end].to_owned());
                }
            }
        }
        for (at, _) in src.match_indices("p(&[") {
            let rest = &src[at + 4..];
            if let Some(end) = rest.find(']') {
                names.extend(quoted(&rest[..end]));
            }
        }
        names
    }

    fn set(list: &[&str]) -> BTreeSet<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn every_list_is_sorted_and_names_each_parameter_once() {
        for list in [DIODE, BJT, MOS1, MOS2, MOS3, SW, CSW] {
            assert!(list.windows(2).all(|w| w[0] < w[1]), "{list:?}");
            assert!(list.contains(&"level") && list.contains(&"tnom"));
        }
    }

    #[test]
    fn the_lists_hold_every_name_the_devices_read() {
        let diode = read_names(include_str!("diode.rs"));
        assert!(diode.contains("cjo") && diode.contains("ibv"), "{diode:?}");
        assert!(diode.is_subset(&set(DIODE)), "{diode:?}");
        let bjt = read_names(include_str!("bjt.rs"));
        assert!(bjt.contains("vaf") && bjt.contains("va"), "{bjt:?}");
        assert!(bjt.is_subset(&set(BJT)), "{bjt:?}");
        let mos = read_names(include_str!("mos.rs"));
        let every: BTreeSet<String> = [MOS1, MOS2, MOS3].iter().flat_map(|l| set(l)).collect();
        assert!(mos.contains("kappa") && mos.contains("tox"), "{mos:?}");
        assert!(mos.is_subset(&every), "{mos:?}");
        let switch = read_names(include_str!("switch.rs"));
        let switches: BTreeSet<String> = set(SW).union(&set(CSW)).cloned().collect();
        assert!(switch.is_subset(&switches), "{switch:?}");
        let junction = read_names(include_str!("junction.rs"));
        assert!(junction.contains("tnom"), "{junction:?}");
    }

    #[test]
    fn noise_and_level_terms_are_left_out_where_no_analysis_reads_them() {
        for (kind, level) in [("d", 1), ("npn", 1), ("nmos", 1), ("pmos", 3), ("sw", 1)] {
            let known = known(kind, level).unwrap();
            assert!(!known.contains(&"kf") && !known.contains(&"af"), "{kind}");
        }
        assert!(!known("nmos", 1).unwrap().contains(&"kappa"));
        assert!(known("nmos", 3).unwrap().contains(&"kappa"));
        assert!(known("pmos", 2).unwrap().contains(&"neff"));
        assert!(!known("nmos", 3).unwrap().contains(&"lambda"));
        assert_eq!(known("pnp", 1), known("npn", 9));
        assert_eq!(known("nmos", 4), None);
        assert_eq!(known("r", 1), None);
    }
}
