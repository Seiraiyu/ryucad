//! The clearance gaps an import's own rounding put under their rule
//! (#2501): found at import, where the source's own integers can still be
//! asked, kept in its record, and left out of DRC while nothing about them
//! has changed. A gap that is short in the source itself is never one.

use super::model::Key;
use super::record::Record;
use crate::altium::gap::End;
use crate::board::drc::{BoardCheck, Finding};
use crate::board::file as bf;
use crate::board::load::BoardFiles;
use crate::board::occ::Occ;
use crate::error::Code;
use crate::id::Id;
use crate::library::Loaded;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// The most a gap may be short here, nm: what rounding both items and the
/// rule can take off it. One that is shorter than this here and keeps its
/// rule in the source differs by more than rounding, and stays an error.
pub const MOST_NM: i64 = 10;

/// A gap under its rule here that keeps it in the source.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rounded {
    /// Its finding's ID.
    pub id: String,
    /// The rule and the gap as they came in.
    pub rule_nm: i64,
    pub distance_nm: i64,
    /// The files its two items are drawn by: it holds only while each is
    /// as the import wrote it.
    pub files: Vec<String>,
}

/// Those that hold on a board now, by finding: the rule and the gap.
pub type Held = BTreeMap<String, (i64, i64)>;

/// Whether `f` is a gap `held` says only rounding made short.
pub fn is_held(held: &Held, f: &Finding) -> bool {
    !held.is_empty()
        && held
            .get(&f.id)
            .is_some_and(|(rule, gap)| measured(f) == Some((*rule, *gap)))
}

/// A clearance finding's rule and gap.
fn measured(f: &Finding) -> Option<(i64, i64)> {
    if !matches!(f.code, Code::DrcClearance | Code::DrcHoleClearance) {
        return None;
    }
    Some((
        f.details["rule_nm"].as_i64()?,
        f.details["distance_nm"].as_i64()?,
    ))
}

/// The file of a footprint of the project's own library, by a part's
/// reference to it; an import writes no other library's.
fn footprint_path(of: &str) -> Option<String> {
    let id = of.strip_prefix("lib/self/footprint/")?;
    Some(format!("library/footprints/{id}.json"))
}

/// The gaps of board `bid`, checked as the import wrote it, that `b`'s
/// source keeps at their rule.
pub fn of_board(name: &Id, bid: &Id, b: &super::model::Board, check: &BoardCheck) -> Vec<Rounded> {
    if b.in_file == Default::default() {
        return Vec::new();
    }
    let short: Vec<(&Finding, i64, i64)> = check
        .raw
        .iter()
        .filter_map(|f| {
            let (rule, gap) = measured(f)?;
            (f.refs.len() == 2 && rule - gap <= MOST_NM).then_some((&**f, rule, gap))
        })
        .collect();
    if short.is_empty() {
        return Vec::new();
    }
    // Each item by its reference: how the source names it, and its files.
    let mut ends: BTreeMap<String, (End, Vec<String>)> = BTreeMap::new();
    for (folder, keys) in [
        (bf::TRACKS, b.tracks.keys().collect::<Vec<_>>()),
        (bf::VIAS, b.vias.keys().collect()),
    ] {
        for k in keys {
            let id = super::write::id_of(name, k);
            let file = vec![bf::route_path(bid, folder, &id)];
            let r = format!("{bid}:{}/{id}", k.kind);
            ends.insert(format!("{r}#hole"), (End::Drill(k.clone()), file.clone()));
            ends.insert(r, (End::Item(k.clone()), file));
        }
    }
    let paths: BTreeMap<String, &Vec<Key>> = b
        .placements
        .keys()
        .map(|p| (super::write::occ_ref(name, p), p))
        .collect();
    for ((occ, pad), r) in &check.conn.built.pads {
        let (Some(path), Some(fp)) = (
            paths.get(occ),
            check
                .rules
                .parts
                .get(occ)
                .and_then(|p| footprint_path(p.footprint.as_ref()?)),
        ) else {
            continue;
        };
        let files = vec![bf::placement_path(bid, occ), fp];
        let at = || ((*path).clone(), pad.clone());
        let (p, n) = at();
        ends.insert(
            format!("{}#hole", r.reference),
            (End::PadDrill(p, n), files.clone()),
        );
        let (p, n) = at();
        ends.insert(r.reference.clone(), (End::Pad(p, n), files));
    }
    let mut out: Vec<Rounded> = short
        .into_iter()
        .filter_map(|(f, rule_nm, distance_nm)| {
            let (a, b_) = (ends.get(&f.refs[0])?, ends.get(&f.refs[1])?);
            if !b.in_file.keeps(&a.0, &b_.0, rule_nm) {
                return None;
            }
            let files: BTreeSet<&String> = a.1.iter().chain(&b_.1).collect();
            Some(Rounded {
                id: f.id.clone(),
                rule_nm,
                distance_nm,
                files: files.into_iter().cloned().collect(),
            })
        })
        .collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out.dedup_by(|a, b| a.id == b.id);
    out
}

/// The recorded gaps of board `b` that still hold: every file as the
/// import wrote it, the parts' footprints too.
pub fn held(imports: &BTreeMap<Id, Loaded<Record>>, b: &BoardFiles, occs: &[Occ]) -> Held {
    let mut out = Held::new();
    let records = imports.values().filter_map(|l| l.item.as_ref().ok());
    for r in records.filter(|r| !r.rounded.is_empty()) {
        let folder = bf::board_dir(&b.id) + "/";
        let mut same: BTreeMap<&str, bool> = BTreeMap::new();
        let by_occ: BTreeMap<&str, &Occ> = occs.iter().map(|o| (o.reference.as_str(), o)).collect();
        for g in &r.rounded {
            let mut whole = true;
            for path in &g.files {
                whole &= *same.entry(path).or_insert_with(|| {
                    let Some(then) = r.written.get(path) else {
                        return false;
                    };
                    let now = match path.strip_prefix(folder.as_str()) {
                        Some(p) => b
                            .hashes
                            .get(p)
                            .map(|h| blake3::Hash::from_bytes(*h).to_hex().to_string()),
                        None => footprint_hash(path, occs),
                    };
                    now.as_ref() == Some(then)
                });
            }
            // A part given another footprint since.
            whole = whole
                && g.files.iter().all(|p| {
                    let Some(occ) = p
                        .strip_prefix(folder.as_str())
                        .and_then(|p| p.strip_prefix(bf::PLACEMENTS)?.strip_prefix('/'))
                        .and_then(|p| bf::occurrence_of(p.strip_suffix(".json")?))
                    else {
                        return true;
                    };
                    by_occ
                        .get(occ.as_str())
                        .and_then(|o| o.footprint_ref.as_deref())
                        .and_then(footprint_path)
                        .is_some_and(|f| g.files.contains(&f))
                });
            if whole {
                out.insert(g.id.clone(), (g.rule_nm, g.distance_nm));
            }
        }
    }
    out
}

/// The hash of a footprint's file, from the footprint as the board places
/// it: its canonical text is the file an import writes.
fn footprint_hash(path: &str, occs: &[Occ]) -> Option<String> {
    let f = occs
        .iter()
        .find(|o| {
            o.footprint_ref
                .as_deref()
                .and_then(footprint_path)
                .as_deref()
                == Some(path)
        })?
        .footprint?;
    let text = crate::doc::to_string(f, crate::footprint::KIND, crate::footprint::format_of(f));
    Some(blake3::hash(text.as_bytes()).to_hex().to_string())
}
