//! Boards in a merge (design 1035, plan 14.C): each merged board's
//! findings that neither side has, mapped to the files of the objects
//! they name, blamed on the side whose files changed those objects since
//! the base, and planned as `merge status` items with repairs that take a
//! side's objects back to the base.

use super::drc::Finding;
use crate::id::Id;
use crate::project::Project;
use crate::source::join;
use ryu_session::fresh::Files;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// Each name a board's references may give a part (its designator, else
/// its occurrence path) and each occurrence path, to its occurrence: on
/// every side given, the first side's names first.
pub fn occurrence_names(sides: &[&Project], board: &Id) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for p in sides {
        let Some(design) = p
            .boards
            .get(board)
            .and_then(|b| b.board.item.as_ref().ok())
            .map(|b| b.design.clone())
        else {
            continue;
        };
        let Ok((_, occs)) = super::occ::occurrences(p, &design) else {
            continue;
        };
        for o in occs {
            out.entry(o.label().to_owned())
                .or_insert_with(|| o.reference.clone());
            out.entry(o.reference.clone())
                .or_insert_with(|| o.reference.clone());
        }
    }
    out
}

/// The file a board reference names: an object's, a part's (or its
/// pad's) placement, `board.json` for the outline and `rules.json` for a
/// waiver; `None` for a net or a layer, which no one file holds.
pub fn path_of(board: &Id, reference: &str, names: &BTreeMap<String, String>) -> Option<String> {
    let rest = reference.strip_prefix(&format!("{board}:"))?;
    let dir = super::file::board_dir(board);
    if rest == "outline" {
        return Some(super::file::board_path(board));
    }
    if rest.starts_with("waiver/") {
        return Some(join(&dir, super::file::RULES_FILE));
    }
    if rest.starts_with("net:") || rest.starts_with("layer/") {
        return None;
    }
    for (kind, folder, word) in super::diff::KINDS {
        if kind == "placements" {
            continue;
        }
        if let Some(id) = rest.strip_prefix(&format!("{word}/")) {
            let id = id.split(['/', '#']).next()?;
            return Some(join(&join(&dir, folder), &format!("{id}.json")));
        }
    }
    // A part, or a pad of it: the longest leading path that names one.
    let parts: Vec<&str> = rest.split('/').collect();
    (1..=parts.len())
        .rev()
        .find_map(|n| names.get(&parts[..n].join("/")))
        .map(|occ| super::file::placement_path(board, occ))
}

/// Every reference a finding names: its own, and its details' (a short's
/// `contacts` and `holes`, a claim mismatch's `items[].item`).
pub fn references(f: &Finding) -> BTreeSet<String> {
    let mut out: BTreeSet<String> = f.refs.iter().cloned().collect();
    let strs = |v: &Value| -> Vec<String> {
        v.as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_str().map(str::to_owned))
            .collect()
    };
    for pair in f.details["contacts"].as_array().into_iter().flatten() {
        out.extend(strs(pair));
    }
    out.extend(strs(&f.details["holes"]));
    for item in f.details["items"].as_array().into_iter().flatten() {
        if let Some(r) = item["item"].as_str() {
            out.insert(r.to_owned());
        }
    }
    out
}

/// Each net's tracks, vias and pours on board `board`, by file, over
/// every side given.
pub fn net_objects(board: &Id, sides: &[&Files]) -> BTreeMap<String, BTreeSet<String>> {
    let dir = super::file::board_dir(board);
    let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for files in sides {
        for folder in [super::file::TRACKS, super::file::VIAS, super::file::POURS] {
            let prefix = format!("{dir}/{folder}/");
            for (path, bytes) in files.range(prefix.clone()..) {
                if !path.starts_with(&prefix) {
                    break;
                }
                let net = crate::validate::json_of(bytes)
                    .and_then(|v| v["net"].as_str().map(str::to_owned));
                if let Some(n) = net {
                    out.entry(n).or_default().insert(path.clone());
                }
            }
        }
    }
    out
}

/// The files finding `f` of board `board` stands on: what its references
/// name, an open's net's copper, and the board's `board.json` and
/// `rules.json` (a rule or outline changed on one side is a cause of what
/// the other side's copper breaks).
pub fn objects(
    board: &Id,
    f: &Finding,
    names: &BTreeMap<String, String>,
    nets: &BTreeMap<String, BTreeSet<String>>,
) -> BTreeSet<String> {
    let mut out: BTreeSet<String> = references(f)
        .iter()
        .filter_map(|r| path_of(board, r, names))
        .collect();
    if let Some(n) = f.details["net"].as_str() {
        out.extend(nets.get(n).cloned().unwrap_or_default());
    }
    out.insert(super::file::board_path(board));
    out.insert(join(
        &super::file::board_dir(board),
        super::file::RULES_FILE,
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Code;
    use serde_json::json;

    fn id(s: &str) -> Id {
        Id::parse(s, "board").unwrap()
    }

    fn finding(code: Code, refs: &[&str], details: Value) -> Finding {
        super::super::drc::finding(
            code,
            crate::fault::Severity::Error,
            "main",
            refs.iter().map(|s| s.to_string()).collect(),
            String::new(),
            details,
        )
    }

    #[test]
    fn references_name_their_files() {
        let names: BTreeMap<String, String> = [
            ("R2", "r2"),
            ("r2", "r2"),
            ("s1/u1", "s1/u1"),
            ("U1", "s1/u1"),
        ]
        .into_iter()
        .map(|(a, b)| (a.to_owned(), b.to_owned()))
        .collect();
        let b = id("main");
        let p = |r: &str| path_of(&b, r, &names);
        assert_eq!(
            p("main:track/tscl").as_deref(),
            Some("boards/main/tracks/tscl.json")
        );
        assert_eq!(
            p("main:via/v1").as_deref(),
            Some("boards/main/vias/v1.json")
        );
        assert_eq!(
            p("main:pour/gnd#2").as_deref(),
            Some("boards/main/pours/gnd.json")
        );
        assert_eq!(
            p("main:R2/1").as_deref(),
            Some("boards/main/placements/r2.json")
        );
        assert_eq!(
            p("main:r2").as_deref(),
            Some("boards/main/placements/r2.json")
        );
        assert_eq!(
            p("main:s1/u1/3").as_deref(),
            Some("boards/main/placements/s1.u1.json")
        );
        assert_eq!(p("main:outline").as_deref(), Some("boards/main/board.json"));
        assert_eq!(
            p("main:waiver/w1").as_deref(),
            Some("boards/main/rules.json")
        );
        assert_eq!(p("main:net:sda"), None);
        assert_eq!(p("other:track/x"), None, "another board's");
    }

    #[test]
    fn a_shorts_contacts_and_an_opens_net_are_its_objects() {
        let b = id("main");
        let short = finding(
            Code::NetShort,
            &["main:R1/1", "main:R2/2"],
            json!({"contacts": [["main:track/a", "main:via/v"]], "holes": ["main:hole/h"]}),
        );
        let names = BTreeMap::from([("R1".to_owned(), "r1".to_owned())]);
        let o = objects(&b, &short, &names, &BTreeMap::new());
        for want in [
            "boards/main/placements/r1.json",
            "boards/main/tracks/a.json",
            "boards/main/vias/v.json",
            "boards/main/holes/h.json",
            "boards/main/board.json",
            "boards/main/rules.json",
        ] {
            assert!(o.contains(want), "{want} in {o:?}");
        }
        let open = finding(Code::NetOpen, &["main:R1/1"], json!({"net": "sda"}));
        let nets = BTreeMap::from([(
            "sda".to_owned(),
            BTreeSet::from(["boards/main/tracks/t9.json".to_owned()]),
        )]);
        assert!(objects(&b, &open, &names, &nets).contains("boards/main/tracks/t9.json"));
    }
}
