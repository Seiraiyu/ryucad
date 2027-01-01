//! Boards in a merge (design 1035, plan 14.C): each merged board's
//! findings that neither side has, mapped to the files of the objects
//! they name, blamed on the side whose files changed those objects since
//! the base, and planned as `merge status` items with repairs that take a
//! side's objects back to the base.

use super::drc::{Finding, Found};
use crate::error::Code;
use crate::id::Id;
use crate::project::Project;
use crate::source::join;
use crate::validate::Sides;
use ryu_session::fresh::Files;
use serde_json::Value;
use std::borrow::Borrow;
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

/// Each occurrence of the board's design to the name its references give
/// it: its designator, else its path.
pub fn part_labels(p: &Project, board: &Id) -> BTreeMap<String, String> {
    let design = p
        .boards
        .get(board)
        .and_then(|b| b.board.item.as_ref().ok())
        .map(|b| b.design.clone());
    let Some(Ok((_, occs))) = design.map(|d| super::occ::occurrences(p, &d)) else {
        return BTreeMap::new();
    };
    occs.iter()
        .map(|o| (o.reference.clone(), o.label().to_owned()))
        .collect()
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

/// Each net's parts on board `board`, by placement file: every
/// occurrence with a pad on it, on every side given. A finding that names
/// a net (an open's, a claim mismatch's) stands on them too: a part moved
/// onto copper of another net is named by neither.
pub fn net_parts(sides: &[&Project], board: &Id) -> BTreeMap<String, BTreeSet<String>> {
    let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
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
            for net in o.nets.values() {
                out.entry(net.clone())
                    .or_default()
                    .insert(super::file::placement_path(board, &o.reference));
            }
        }
    }
    out
}

/// The files finding `f` of board `board` stands on: what its references
/// name, the copper and parts of the net it names (an open's, a claim
/// mismatch's), and the board's `board.json` and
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

/// Codes whose findings read the design's netlist: a side that changed
/// the design reaches them as well as one that changed the board.
pub const NETLIST_CODES: &[Code] = &[
    Code::NetOpen,
    Code::NetShort,
    Code::CopperDangling,
    Code::NetClaimMismatch,
    Code::BoardUnplaced,
    Code::BoardPlacementOrphan,
];

/// The folders a design is read from.
const DESIGN: &[&str] = &["blocks/", "designs/", "rails/", "classes/"];

/// What each side changed of a finding's objects since the base, and
/// whether each changed the design (only for [`NETLIST_CODES`]).
#[derive(Debug, Default, PartialEq)]
pub struct Blamed {
    pub ours: Vec<String>,
    pub theirs: Vec<String>,
    pub design: (bool, bool),
}

impl Blamed {
    fn reach(&self) -> (bool, bool) {
        (
            !self.ours.is_empty() || self.design.0,
            !self.theirs.is_empty() || self.design.1,
        )
    }

    /// Both sides reach it, and one of them through the board's files.
    pub fn clash(&self) -> bool {
        let (o, t) = self.reach();
        o && t && (!self.ours.is_empty() || !self.theirs.is_empty())
    }

    /// `ours`, `theirs`, or `both` (both, or neither).
    pub fn cause(&self) -> &'static str {
        let (o, t) = self.reach();
        crate::clash::cause(o, t)
    }
}

/// Which of `objects` each side changed since the base (added, removed
/// or changed), and for a netlist code whether it changed the design.
pub fn blame(objects: &BTreeSet<String>, code: Code, sides: &Sides) -> Blamed {
    let changed = |side: &Files, p: &String| side.get(p) != sides.base.get(p);
    let design = |side: &Files| {
        side.keys()
            .chain(sides.base.keys())
            .filter(|p| DESIGN.iter().any(|d| p.starts_with(d)))
            .any(|p| changed(side, p))
    };
    let netlist = NETLIST_CODES.contains(&code);
    Blamed {
        ours: objects
            .iter()
            .filter(|p| changed(&sides.ours, p))
            .cloned()
            .collect(),
        theirs: objects
            .iter()
            .filter(|p| changed(&sides.theirs, p))
            .cloned()
            .collect(),
        design: (
            netlist && design(&sides.ours),
            netlist && design(&sides.theirs),
        ),
    }
}

/// Each merged board's check, as the session keeps it.
pub type Checks = BTreeMap<Id, crate::error::Result<std::sync::Arc<super::drc::BoardCheck>>>;

/// Whether a merged board has anything to judge: a finding not waived,
/// or a check that failed.
pub fn anything(checks: &Checks) -> bool {
    checks.values().any(|c| match c {
        Ok(c) => c.findings.iter().any(|f| f.waived.is_none()),
        Err(_) => true,
    })
}

/// Board `id`'s findings in `p`, those past DRC's limit too: none when
/// `p` has no such board.
pub(crate) fn findings_of(p: &Project, id: &Id) -> crate::error::Result<Found> {
    match p.boards.get(id) {
        None => Ok(Vec::new().into()),
        Some(b) => super::drc::check(p, b).map(|c| c.uncapped()),
    }
}

/// The IDs of a side's findings for board `id`, `None` when its check
/// fails there.
fn side_ids(p: &Project, id: &Id) -> Option<BTreeSet<String>> {
    let found = findings_of(p, id).ok()?;
    Some(found.iter().map(|f| f.id.clone()).collect())
}

/// What the merged boards add to `merge status`.
#[derive(Default)]
pub struct Judged {
    /// `board_clash` and `board_unchecked`: they block the commit and
    /// hold the layout merge back.
    pub clashes: Vec<Value>,
    /// One side's board faults (`merge_faults`): they block the commit.
    pub faults: Vec<Value>,
    /// Board errors a side shares: listed, not blocking.
    pub already: Vec<Value>,
    /// Board warnings new in the merge: listed, not blocking.
    pub warnings: Vec<Value>,
}

/// Each merged board judged against its sides: errors neither side has
/// as items, errors a side has as `already`, new warnings as `warnings`.
/// The sides' boards are checked only when the merged board has a
/// finding.
pub(crate) fn judge(
    root: &std::path::Path,
    p: &Project,
    checks: &Checks,
    three: &crate::clash::Three,
    sides: &Sides,
    full: &Files,
) -> Judged {
    let mut out = Judged::default();
    for (id, check) in checks {
        let check = match check {
            Ok(c) => c,
            Err(e) => {
                // Listed only when each side's own board checked.
                let side_ok = |q: &Project| findings_of(q, id).is_ok();
                if side_ok(three.ours) && side_ok(three.theirs) {
                    let mut x = crate::validate::item(
                        format!("board:{id}#unchecked"),
                        "board_unchecked",
                        vec![super::file::board_path(id)],
                        serde_json::json!({"board": id, "refs": []}),
                        "both",
                        format!("board {id} can't be checked in the merge: {}", e.message),
                    );
                    x["error"] = serde_json::json!(e);
                    out.clashes.push(x);
                } else {
                    out.already.push(
                        serde_json::json!({"code": "board_unchecked", "board": id, "error": e}),
                    );
                }
                continue;
            }
        };
        if !check.findings.iter().any(|f| f.waived.is_none()) {
            continue;
        }
        let (o, t) = rayon::join(|| side_ids(three.ours, id), || side_ids(three.theirs, id));
        let shared = |f: &Finding| {
            [&o, &t]
                .iter()
                .any(|s| s.as_ref().is_some_and(|s| s.contains(&f.id)))
        };
        let mut named: Vec<&Project> = vec![p, three.ours, three.theirs];
        named.extend(three.base);
        let names = occurrence_names(&named, id);
        let mut nets = net_objects(id, &[full, &sides.ours, &sides.theirs, &sides.base]);
        for (net, parts) in net_parts(&named, id) {
            nets.entry(net).or_default().extend(parts);
        }
        // Judged by every finding: one the sides' own lists leave out past
        // DRC's limit isn't new, and a new one the merge's list leaves out
        // is. What both have is listed as DRC lists it, and at most as many
        // new ones of a code: the rest are found once those are settled.
        let all = check.uncapped();
        let now: BTreeSet<String> = (all.iter())
            .filter(|f| f.is_error())
            .map(|f| f.id.clone())
            .collect();
        let mut new: Vec<std::sync::Arc<Finding>> = (all.iter())
            .filter(|f| f.waived.is_none() && !shared(f))
            .cloned()
            .collect();
        super::drc::cap(&mut new);
        let listed = (check.findings.iter()).filter(|f| f.waived.is_none() && shared(f));
        for (f, both) in (listed.map(|f| (f, true))).chain(new.iter().map(|f| (&**f, false))) {
            match (f.is_error(), both) {
                (true, true) => out.already.push(serde_json::json!(f)),
                (true, false) => {
                    let blamed = blame(&objects(id, f, &names, &nets), f.code, sides);
                    match item(id, f, &blamed, sides) {
                        (true, mut x) => {
                            for r in x["repairs"].as_array_mut().into_iter().flatten() {
                                r["leaves"] =
                                    serde_json::json!(leaves(root, full, id, r, sides, &shared));
                            }
                            withhold(&mut x, &now);
                            out.clashes.push(x)
                        }
                        (false, x) => out.faults.push(x),
                    }
                }
                (false, false) => out.warnings.push(serde_json::json!(f)),
                (false, true) => {}
            }
        }
    }
    out
}

/// One board finding new in the merge as a `merge status` item: a
/// `board_clash` when both sides reach it, else `merge_faults` blamed on
/// the side that does. The bool says which.
pub fn item(board: &Id, f: &Finding, b: &Blamed, sides: &Sides) -> (bool, Value) {
    let files: Vec<String> = b
        .ours
        .iter()
        .chain(&b.theirs)
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let concerns = serde_json::json!({"board": board, "refs": f.refs});
    if b.clash() {
        let mut objects: Vec<Value> = b
            .ours
            .iter()
            .map(|p| serde_json::json!({"file": p, "side": "ours"}))
            .chain(
                b.theirs
                    .iter()
                    .map(|p| serde_json::json!({"file": p, "side": "theirs"})),
            )
            .collect();
        objects.sort_by(|x, y| x["file"].as_str().cmp(&y["file"].as_str()));
        let mut x = crate::validate::item(
            format!("board:{board}/{}", f.id),
            "board_clash",
            files,
            concerns,
            "both",
            format!(
                "board {board}: {} (ours changed {}, theirs {})",
                f.message,
                list(&b.ours, b.design.0),
                list(&b.theirs, b.design.1)
            ),
        );
        x["finding"] = serde_json::json!(f);
        x["objects"] = serde_json::json!(objects);
        x["repairs"] = serde_json::json!(repairs(board, f, b, sides));
        (true, x)
    } else {
        let mut x = crate::validate::item(
            format!("faults:board:{board}/{}", f.id),
            "merge_faults",
            files.clone(),
            concerns,
            b.cause(),
            format!(
                "the merge leaves board {board} a finding neither side had: {}",
                f.message
            ),
        );
        x["finding"] = serde_json::json!(f);
        x["touched"] = serde_json::json!(files);
        (false, x)
    }
}

/// `tracks/a.json, vias/v.json` (each file less the board's folder), and
/// `the design` when it changed it; `nothing on the board` when neither.
fn list(files: &[String], design: bool) -> String {
    let mut out: Vec<String> = files
        .iter()
        .map(|p| p.splitn(3, '/').nth(2).unwrap_or(p).to_owned())
        .collect();
    if design {
        out.push("the design".to_owned());
    }
    if out.is_empty() {
        "nothing on the board".to_owned()
    } else {
        out.join(", ")
    }
}

/// A side's board objects taken back to the base: each file the base
/// has restored, each it hasn't removed.
fn writes(back: &[String], sides: &Sides) -> Vec<Value> {
    back.iter()
        .map(|p| {
            let change = if sides.base.contains_key(p) {
                "restored"
            } else {
                "removed"
            };
            serde_json::json!({"path": p, "change": change})
        })
        .collect()
}

/// The repairs a clash offers: `keep_ours` (theirs' objects back to the
/// base) and `keep_theirs`, the smaller undo first, none for a side that
/// reached the finding only through the design; for an orphaned
/// placement, `unplace` alone.
fn repairs(board: &Id, f: &Finding, b: &Blamed, sides: &Sides) -> Vec<Value> {
    // A placement whose occurrence the merged design lost: unplaced, its
    // own tracks left for DRC to report (design 1035).
    if f.code == Code::BoardPlacementOrphan {
        let Some(occ) = f.details["occurrence"].as_str() else {
            return Vec::new();
        };
        return vec![serde_json::json!({
            "id": "unplace",
            "summary": format!("unplace {occ}: its placement removed, its tracks left"),
            "writes": [{"path": super::file::placement_path(board, occ), "change": "removed"}],
        })];
    }
    let keep = |kept: &str, other: &str, back: &[String]| {
        (!back.is_empty()).then(|| {
            serde_json::json!({
                "id": format!("keep_{kept}"),
                "summary": format!(
                    "keep {kept}' board: {other}' {} taken back to the base",
                    list(back, false)
                ),
                "writes": writes(back, sides),
            })
        })
    };
    let ours = keep("ours", "theirs", &b.theirs);
    let theirs = keep("theirs", "ours", &b.ours);
    let pair = if b.theirs.len() <= b.ours.len() {
        [ours, theirs]
    } else {
        [theirs, ours]
    };
    pair.into_iter().flatten().collect()
}

/// What board `board` would still find after `repair` (its `writes`
/// applied to the merge's files `full`) that neither side has: the
/// errors as `{id, code, message}`. An error loading or checking the
/// result is one entry naming it.
pub fn leaves(
    root: &std::path::Path,
    full: &Files,
    board: &Id,
    repair: &Value,
    sides: &Sides,
    on_a_side: &dyn Fn(&Finding) -> bool,
) -> Vec<Value> {
    let mut files = full.clone();
    for w in repair["writes"].as_array().into_iter().flatten() {
        let path = w["path"].as_str().unwrap_or_default();
        match (w["change"].as_str(), sides.base.get(path)) {
            (Some("restored"), Some(b)) => {
                files.insert(path.to_owned(), b.clone());
            }
            _ => {
                files.remove(path);
            }
        }
    }
    let checked = crate::validate::project_over(root, &files).and_then(|p| findings_of(&p, board));
    match checked {
        Ok(found) => found
            .iter()
            .filter(|f| f.is_error() && !on_a_side(f))
            .map(|f| serde_json::json!({"id": f.id, "code": f.code, "message": f.message}))
            .collect(),
        Err(e) => vec![serde_json::json!({"code": e.code, "message": e.message})],
    }
}

/// Moves each of item `x`'s repairs that `merge resolve` would refuse to
/// `withheld` (ryueda 22.A, report 1392): one whose `leaves` holds an
/// error the merged board hasn't now (`now`, its error IDs), or says the
/// board wouldn't check (an entry with no ID). An error already there is
/// no refusal: resolve refuses only what a batch adds.
pub fn withhold(x: &mut Value, now: &BTreeSet<String>) {
    let all = x["repairs"].as_array().cloned().unwrap_or_default();
    let (kept, held): (Vec<Value>, Vec<Value>) = all.into_iter().partition(|r| {
        r["leaves"]
            .as_array()
            .into_iter()
            .flatten()
            .all(|l| l["id"].as_str().is_some_and(|id| now.contains(id)))
    });
    x["repairs"] = serde_json::json!(kept);
    if !held.is_empty() {
        x["withheld"] = serde_json::json!(held);
    }
}

/// `drc_failed` when `found` holds an unwaived error not in `before`
/// (the merged board's errors): a repair may not add one.
pub fn refuse_added<F: Borrow<Finding>>(
    board: &str,
    found: &[F],
    before: &BTreeSet<String>,
) -> crate::error::Result<()> {
    let added: Vec<&Finding> = found
        .iter()
        .map(Borrow::borrow)
        .filter(|f| f.is_error() && !before.contains(&f.id))
        .collect();
    refuse(board, added)
}

/// `drc_failed` when `found` holds an unwaived error that no error of
/// `before` explains: one of its code sharing a reference with it (an
/// open that grew by a part keeps its references, not its ID). What
/// `keep_both` may not add (ryueda 22.A).
pub fn refuse_new<F: Borrow<Finding>>(
    board: &str,
    found: &[F],
    before: &[F],
) -> crate::error::Result<()> {
    let had: BTreeSet<&str> = before.iter().map(|g| g.borrow().id.as_str()).collect();
    let added: Vec<&Finding> = found
        .iter()
        .map(Borrow::borrow)
        .filter(|f| !had.contains(f.id.as_str()))
        .filter(|f| {
            f.is_error()
                && !before
                    .iter()
                    .map(Borrow::borrow)
                    .any(|g| g.code == f.code && g.refs.iter().any(|r| f.refs.contains(r)))
        })
        .collect();
    refuse(board, added)
}

/// `drc_failed` naming `added`, or nothing when it is empty.
fn refuse(board: &str, added: Vec<&Finding>) -> crate::error::Result<()> {
    match added.first() {
        None => Ok(()),
        Some(first) => Err(crate::error::Error::new(
            Code::DrcFailed,
            format!(
                "the repairs would leave board {board} {} error(s) the merge didn't have: {}",
                added.len(),
                first.message
            ),
        )
        .with(
            "report",
            serde_json::json!({"board": board, "findings": added, "drc": {"errors": added.len()}}),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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

    fn files(list: &[(&str, &str)]) -> Files {
        list.iter()
            .map(|(p, b)| (p.to_string(), b.as_bytes().to_vec().into()))
            .collect()
    }

    #[test]
    fn blame_takes_each_sides_changed_objects_and_the_design_for_netlist_codes() {
        let base = files(&[
            ("boards/main/tracks/a.json", "1"),
            ("blocks/b/nets/n.json", "1"),
        ]);
        let ours = files(&[
            ("boards/main/tracks/a.json", "2"),
            ("blocks/b/nets/n.json", "1"),
        ]);
        let theirs = files(&[
            ("boards/main/tracks/a.json", "1"),
            ("boards/main/tracks/b.json", "1"),
            ("blocks/b/nets/n.json", "2"),
        ]);
        let sides = crate::validate::Sides { base, ours, theirs };
        let objs: BTreeSet<String> = ["boards/main/tracks/a.json", "boards/main/tracks/b.json"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let b = blame(&objs, Code::DrcClearance, &sides);
        assert_eq!(b.ours, vec!["boards/main/tracks/a.json"]);
        assert_eq!(b.theirs, vec!["boards/main/tracks/b.json"]);
        assert!(b.clash());
        assert_eq!(b.cause(), "both");
        // Theirs only changed the design: a clearance isn't theirs.
        let only_a: BTreeSet<String> = ["boards/main/tracks/a.json".to_owned()].into();
        let b = blame(&only_a, Code::DrcClearance, &sides);
        assert!(!b.clash());
        assert_eq!(b.cause(), "ours");
        // An open reads the netlist: theirs' design change reaches it.
        let b = blame(&only_a, Code::NetOpen, &sides);
        assert!(b.clash(), "{b:?}");
        assert!(b.theirs.is_empty() && b.design.1);
    }

    #[test]
    fn the_smaller_undo_is_offered_first_and_each_plans_its_writes() {
        let base = files(&[("boards/main/tracks/a.json", "1")]);
        let ours = files(&[
            ("boards/main/tracks/a.json", "2"),
            ("boards/main/vias/v.json", "1"),
        ]);
        let theirs = files(&[
            ("boards/main/tracks/a.json", "1"),
            ("boards/main/tracks/b.json", "1"),
        ]);
        let sides = crate::validate::Sides { base, ours, theirs };
        let b = Blamed {
            ours: vec![
                "boards/main/tracks/a.json".into(),
                "boards/main/vias/v.json".into(),
            ],
            theirs: vec!["boards/main/tracks/b.json".into()],
            design: (false, false),
        };
        let f = finding(Code::DrcClearance, &[], json!(null));
        let r = repairs(&id("main"), &f, &b, &sides);
        let ids: Vec<&str> = r.iter().map(|x| x["id"].as_str().unwrap()).collect();
        assert_eq!(
            ids,
            ["keep_ours", "keep_theirs"],
            "theirs' one file is the smaller undo"
        );
        assert_eq!(
            r[0]["writes"],
            json!([{"path": "boards/main/tracks/b.json", "change": "removed"}])
        );
        assert_eq!(
            r[1]["writes"],
            json!([
                {"path": "boards/main/tracks/a.json", "change": "restored"},
                {"path": "boards/main/vias/v.json", "change": "removed"}
            ])
        );
        // Ours' one file against theirs' two: keep_theirs first.
        let b = Blamed {
            ours: vec!["boards/main/vias/v.json".into()],
            theirs: vec![
                "boards/main/tracks/a.json".into(),
                "boards/main/tracks/b.json".into(),
            ],
            design: (false, false),
        };
        let r = repairs(&id("main"), &f, &b, &sides);
        assert_eq!(r[0]["id"], "keep_theirs");
    }

    #[test]
    fn an_orphan_offers_unplace_alone() {
        let sides = crate::validate::Sides {
            base: files(&[("boards/main/placements/r2.json", "1")]),
            ours: files(&[("boards/main/placements/r2.json", "2")]),
            theirs: files(&[]),
        };
        let b = Blamed {
            ours: vec!["boards/main/placements/r2.json".into()],
            theirs: vec!["boards/main/placements/r2.json".into()],
            design: (false, true),
        };
        let f = finding(
            Code::BoardPlacementOrphan,
            &["main:r2"],
            json!({"occurrence": "r2"}),
        );
        let r = repairs(&id("main"), &f, &b, &sides);
        assert_eq!(r.len(), 1, "{r:?}");
        assert_eq!(r[0]["id"], "unplace");
        assert_eq!(
            r[0]["writes"],
            json!([{"path": "boards/main/placements/r2.json", "change": "removed"}])
        );
    }

    #[test]
    fn a_repair_adding_a_board_error_is_refused() {
        let f = finding(Code::DrcClearance, &["main:track/a"], json!(null));
        let before: BTreeSet<String> = BTreeSet::new();
        let e = refuse_added("main", std::slice::from_ref(&f), &before).unwrap_err();
        assert_eq!(e.code, Code::DrcFailed);
        assert_eq!(e.details["report"]["board"], "main");
        assert_eq!(e.details["report"]["findings"][0]["id"], f.id.as_str());
        let had: BTreeSet<String> = [f.id.clone()].into();
        assert!(refuse_added("main", &[f], &had).is_ok(), "the merge had it");
    }

    #[test]
    fn a_repair_resolve_would_refuse_is_withheld() {
        let now: BTreeSet<String> = ["old".to_owned()].into();
        let r = |id: &str, leaves: Value| serde_json::json!({"id": id, "leaves": leaves});
        let mut x = serde_json::json!({"repairs": [
            r("keep_ours", serde_json::json!([{"id": "old", "code": "drc_clearance"}])),
            r("keep_theirs", serde_json::json!([{"id": "new", "code": "board_unplaced"}])),
            r("unplace", serde_json::json!([{"code": "invalid_document", "message": "m"}])),
        ]});
        withhold(&mut x, &now);
        assert_eq!(x["repairs"].as_array().unwrap().len(), 1, "{x}");
        assert_eq!(
            x["repairs"][0]["id"], "keep_ours",
            "an error already there is no refusal"
        );
        assert_eq!(x["withheld"][0]["id"], "keep_theirs");
        assert_eq!(
            x["withheld"][1]["id"], "unplace",
            "a board that wouldn't check is refused too"
        );
    }
}
