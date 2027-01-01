//! The request guard (ryueda 15.A): every write is judged as a dry run;
//! one that adds a DRC error, other than routing and placing still to
//! do, is refused with `route_blocked` unless `--allow-errors`. The
//! route family certifies itself (`routecmd::certify`) and isn't judged
//! again here. What is left of an error the write took something out of
//! is no new one ([`made`], #2922).

use crate::board::drc::Finding;
use crate::board::file as bf;
use crate::board::routecmd::{as_if_nested, new_errors};
use crate::checks::BoardDelta;
use crate::error::{Code, Error};
use crate::id::Id;
use crate::session::Session;
use crate::write::Writes;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// Findings that say what is still to do, never what a write broke.
const COMPLETENESS: [Code; 2] = [Code::BoardUnplaced, Code::BoardPlacementOrphan];

/// Methods the guard doesn't judge (plan 15.A, question 1920): undo and
/// redo; writes whose point is the judgement (rules, waivers, presets,
/// configuration); imports, library updates and envelopes applied (what
/// they bring is the source's: an enclosure's outline may leave a part
/// too near the new edge, which `board drc` then reports); repairs and
/// merges; and the route family, which certifies itself.
pub const SKIPS: &[&str] = &[
    "undo",
    "redo",
    "board.rules.set",
    "board.rules.unset",
    // ryueda 16.A's scoped rules and severities: their point is the
    // judgement (Q1920).
    "board.rules.add",
    "board.rules.edit",
    "board.rules.remove",
    "board.rules.severity",
    // Board lint's preferences (ryueda 16.H): they price findings.
    "board.lint.configure",
    // ryueda 16.E's rooms: a room is a placement rule, its point the
    // judgement of the parts in and around it, as Q1920's rules.
    "board.room.add",
    "board.room.edit",
    "board.room.delete",
    "board.waive",
    "board.waive_import",
    "preset.create",
    "preset.edit",
    "preset.delete",
    "erc.waive",
    "erc.configure",
    "lint.configure",
    "lint.rule.add",
    "lint.rule.edit",
    "lint.rule.remove",
    "standards.set",
    "import.kicad",
    "import.altium",
    "import.design",
    "import.update",
    "import.forget",
    "board.envelope.apply",
    "lib.add",
    "lib.pin",
    "lib.update",
    "doctor.repair",
    "merge.resolve",
    "board.route",
    "board.pair",
    "board.lanes",
    "board.tune",
    "board.fanout",
    "board.track.drag",
    "board.via.move",
];

/// Whether `method` is judged.
pub fn judges(method: &str) -> bool {
    !SKIPS.contains(&method)
}

/// The errors `boards` added that a write may not add: new legality
/// errors (a joining one only when it joins nets no earlier one did),
/// completeness left out, on any board.
pub fn violations(boards: &[BoardDelta]) -> Vec<(&Id, &Finding)> {
    boards
        .iter()
        .flat_map(|b| {
            new_errors(&b.before, &b.added)
                .into_iter()
                .filter(|f| !COMPLETENESS.contains(&f.code))
                .map(move |f| (&b.board, f))
        })
        .collect()
}

/// Those of `found` ([`violations`]) the write made, without what is left
/// of an error it took something out of (#2922). A finding's ID is of all
/// it names, so four overlapping holes with one deleted are three under a
/// new ID. Asked while the write is still staged.
pub fn made<'a>(
    session: &mut Session,
    boards: &[BoardDelta],
    found: Vec<(&'a Id, &'a Finding)>,
) -> Vec<(&'a Id, &'a Finding)> {
    let mut left: BTreeMap<&Id, BTreeSet<String>> = BTreeMap::new();
    for b in boards {
        let mine: BTreeSet<&str> = (found.iter())
            .filter(|(id, _)| **id == b.board)
            .map(|(_, f)| f.id.as_str())
            .collect();
        if !mine.is_empty()
            // What can't be judged is excused by nothing.
            && let Ok(ids) = leftovers(session, b, &mine)
        {
            left.insert(&b.board, ids);
        }
    }
    (found.into_iter())
        .filter(|(id, f)| !left.get(id).is_some_and(|l| l.contains(&f.id)))
        .collect()
}

/// The IDs among `new` that are leftovers on `b`'s board: an earlier
/// finding of the kind is gone and named all this one names, and this one
/// would be there, the same in every detail, had the write only taken
/// away: with what it added or changed taken off the board too. So an
/// error naming anything the write moved, or held up by anything it
/// added, is the write's.
fn leftovers(
    session: &mut Session,
    b: &BoardDelta,
    new: &BTreeSet<&str>,
) -> crate::error::Result<BTreeSet<String>> {
    let maybe: Vec<Arc<Finding>> = {
        let after = session.board_check(&b.board)?;
        let now: BTreeSet<&str> = after.every().iter().map(|f| f.id.as_str()).collect();
        let gone: Vec<&Finding> = (b.before.iter())
            .filter(|o| o.refs.len() > 1 && !now.contains(o.id.as_str()))
            .map(|o| &**o)
            .collect();
        (after.every().iter())
            .filter(|f| new.contains(f.id.as_str()) && gone.iter().any(|o| within(f, o)))
            .cloned()
            .collect()
    };
    let none = BTreeSet::new();
    if maybe.is_empty() {
        return Ok(none);
    }
    let Some(w) = taken_off(session.dry_writes(), &b.board) else {
        return Ok(none);
    };
    if w.0.is_empty() {
        return Ok(maybe.iter().map(|f| f.id.clone()).collect());
    }
    as_if_nested(session, &b.board, w, |_, c| {
        let there: BTreeMap<&str, &Finding> =
            c.every().iter().map(|f| (f.id.as_str(), &**f)).collect();
        (maybe.iter())
            .filter(|f| {
                there
                    .get(f.id.as_str())
                    .is_some_and(|t| t.message == f.message && t.details == f.details)
            })
            .map(|f| f.id.clone())
            .collect()
    })
}

/// Whether `f` is of `old`'s kind and names nothing `old` didn't.
fn within(f: &Finding, old: &Finding) -> bool {
    f.code == old.code
        // A mandatory lint rule's are of its rule.
        && (f.code != Code::LintMandatory || f.details["rule"] == old.details["rule"])
        && f.refs.iter().all(|r| old.refs.contains(r))
}

/// What takes off `board` all that the staged `writes` put on it; `None`
/// where one wrote anything but an item of this board's, which can't be
/// taken off.
fn taken_off(writes: &[(String, Option<Arc<[u8]>>)], board: &Id) -> Option<Writes> {
    // The last write of a path is what stands.
    let last: BTreeMap<&str, bool> = (writes.iter())
        .map(|(p, bytes)| (p.as_str(), bytes.is_some()))
        .collect();
    let dir = format!("{}/", bf::board_dir(board));
    let mut off = Writes::default();
    for (path, _) in last.into_iter().filter(|(_, put)| *put) {
        let (folder, _) = path.strip_prefix(&dir)?.split_once('/')?;
        if !ITEMS.contains(&folder) {
            return None;
        }
        off.delete(path.to_owned());
    }
    Some(off)
}

/// The folders of a board's items, a file each.
const ITEMS: [&str; 7] = [
    bf::TRACKS,
    bf::VIAS,
    bf::HOLES,
    bf::POURS,
    bf::KEEPOUTS,
    bf::DRAWINGS,
    bf::PLACEMENTS,
];

/// The lists an adding write answers, each in the order of its ops.
const MADE: [&str; 6] = ["tracks", "vias", "holes", "pours", "keepouts", "drawings"];

/// What a refused `--ops` list would have made, by reference, and its
/// entry in the list (from 0): the caller never saw the IDs ryueda made up
/// for them (#2679). `answer` is the write's own, `refs` what the findings name.
pub fn entries(answer: &Value, refs: &[String]) -> Vec<(usize, String)> {
    let lists = MADE.iter().filter_map(|k| answer[*k].as_array());
    let mut out: Vec<(usize, String)> = lists
        .flat_map(|l| l.iter().enumerate())
        .filter_map(|(i, made)| Some((i, made.get("reference")?.as_str()?)))
        .filter(|(_, r)| refs.iter().any(|x| x == r))
        .map(|(i, r)| (i, r.to_owned()))
        .collect();
    out.sort();
    out
}

/// `e` (a [`refusal`]) saying which entries of its `--ops` its findings
/// name.
pub fn with_entries(mut e: Error, entries: &[(usize, String)]) -> Error {
    if entries.is_empty() {
        return e;
    }
    let first = (entries.iter())
        .filter(|(_, r)| e.message.contains(r.as_str()))
        .map(|(i, r)| format!("{r} is --ops entry {i}"))
        .collect::<Vec<_>>();
    if !first.is_empty() {
        e.message = format!("{} ({}, from 0)", e.message, first.join(", "));
    }
    let list: Vec<Value> = (entries.iter())
        .map(|(i, r)| json!({"index": i, "reference": r}))
        .collect();
    e.with("entries", list)
}

/// The refusal: 3p2.A's code and shape, with the board and the fix.
/// `found` is never empty.
pub fn refusal(method: &str, found: &[(&Id, &Finding)]) -> Error {
    let (board, first) = found[0];
    Error::new(
        Code::RouteBlocked,
        format!("DRC refuses {method}: {}", first.message),
    )
    .with("board", format!("board/{board}"))
    .with("by", first.refs.first().cloned().unwrap_or_default())
    .with(
        "findings",
        found.iter().map(|(_, f)| *f).collect::<Vec<_>>(),
    )
    .with(
        "fix",
        "change the write, or write it anyway with --allow-errors",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_skipped_method_is_a_request() {
        let text = include_str!("proto.rs");
        for m in SKIPS {
            assert!(
                text.contains(&format!("rename = \"{m}\"")),
                "{m} isn't a method"
            );
        }
    }
}
