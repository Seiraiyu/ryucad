//! The request guard (ryueda 15.A): every write is judged as a dry run;
//! one that adds a DRC error, other than routing and placing still to
//! do, is refused with `route_blocked` unless `--allow-errors`. The
//! route family certifies itself (`routecmd::certify`) and isn't judged
//! again here.

use crate::board::drc::Finding;
use crate::board::routecmd::new_errors;
use crate::checks::BoardDelta;
use crate::error::{Code, Error};
use crate::id::Id;
use serde_json::{Value, json};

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
