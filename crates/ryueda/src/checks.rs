//! What a write did to the checks (ryueda 15.A): each board's DRC delta
//! (`checks.boards`) on every write, and each design's ERC delta
//! (`checks.erc`) on a dry run. Read from the state the write's dry run
//! put aside ([`Session::dry_before`]) and the state now, so nothing is
//! checked twice.

use crate::board::drc::{self, Finding};
use crate::fault::Severity;
use crate::session::Session;
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// One board's delta: the board, its findings before the write, the
/// findings the write added, and the answer's entry (`{board, revision,
/// drc}`).
pub struct BoardDelta {
    pub board: crate::id::Id,
    pub before: Vec<Finding>,
    pub added: Vec<Finding>,
    pub json: Value,
}

/// Each board whose state the write's dry run put aside (every board
/// whose key the write moved), with its delta, in board order. Empty
/// outside a dry run.
pub fn boards(session: &mut Session) -> Vec<BoardDelta> {
    let mut befores: Vec<(crate::id::Id, Vec<Finding>)> = match session.dry_before() {
        Some((_, lives)) => lives
            .into_iter()
            .map(|(i, f)| (i.clone(), f.iter().map(|x| (**x).clone()).collect()))
            .collect(),
        None => return Vec::new(),
    };
    // A board only documents were written under kept its state: what it
    // finds now it found before (ryueda 20.E), so its delta is empty.
    for id in session.dry_same() {
        if let Some(now) = drc::now(session, &id) {
            befores.push((id, now));
        }
    }
    let mut out = Vec::new();
    for (id, before) in befores {
        // A board the write deleted has nothing to say.
        if !session.project().boards.contains_key(&id) {
            continue;
        }
        let was: BTreeSet<String> = before.iter().map(|f| f.id.clone()).collect();
        let mut added: Vec<Finding> = drc::now(session, &id)
            .unwrap_or_default()
            .into_iter()
            .filter(|f| !was.contains(&f.id))
            .collect();
        // ryueda 16.B: the guard's refusal shows these, fixes and all.
        if let Ok(c) = session.board_check(&id) {
            drc::with_fixes(&c, id.as_str(), &mut added);
        }
        let revision = session
            .project()
            .boards
            .get(&id)
            .map(|b| b.revision.clone());
        let delta = drc::delta(session, &id, Some(before.clone()));
        out.push(BoardDelta {
            json: json!({"board": format!("board/{id}"), "revision": revision, "drc": delta}),
            board: id,
            before,
            added,
        });
    }
    out.sort_by(|a, b| a.board.cmp(&b.board));
    out
}

/// Each design's ERC delta in a dry run, in design order: the findings
/// added, the IDs removed, the errors and warnings after (waived ones
/// left out, as `erc` counts them); `{design, error}` for a design whose
/// netlist the write leaves refused. Designs whose ERC didn't move are
/// left out. Empty outside a dry run.
pub fn erc(session: &Session) -> Vec<Value> {
    let Some((before, _)) = session.dry_before() else {
        return Vec::new();
    };
    let after = session.project();
    let designs: BTreeSet<&crate::id::Id> = before
        .conn
        .designs
        .keys()
        .chain(after.conn.designs.keys())
        .collect();
    let mut out = Vec::new();
    for d in designs {
        if !after.conn.designs.contains_key(d) {
            continue;
        }
        let was = crate::erc::check_design(before, d);
        let now = match crate::erc::check_design(after, d) {
            Ok(n) => n,
            Err(e) => {
                if was.is_ok() {
                    out.push(json!({"design": d, "error": e}));
                }
                continue;
            }
        };
        let was = was.unwrap_or_default();
        let ids: BTreeSet<&str> = was.iter().map(|f| f.id.as_str()).collect();
        let is: BTreeSet<&str> = now.iter().map(|f| f.id.as_str()).collect();
        let added: Vec<&crate::erc::Finding> = now
            .iter()
            .filter(|f| !ids.contains(f.id.as_str()))
            .collect();
        let removed: Vec<&str> = ids.difference(&is).copied().collect();
        if added.is_empty() && removed.is_empty() {
            continue;
        }
        let count = |s: Severity| {
            now.iter()
                .filter(|f| f.severity == s && f.waived.is_none())
                .count()
        };
        out.push(json!({
            "design": d,
            "added": added,
            "removed": removed,
            "errors": count(Severity::Error),
            "warnings": count(Severity::Warning),
        }));
    }
    out
}

/// [`erc`]'s entries cut as `--brief` cuts a DRC delta: the counts and
/// the first five findings added and removed.
pub fn erc_brief(full: Vec<Value>) -> Vec<Value> {
    full.into_iter()
        .map(|mut e| {
            for k in ["added", "removed"] {
                if let Some(a) = e.get(k).and_then(Value::as_array) {
                    let n = a.len();
                    let first: Vec<Value> = a.iter().take(5).cloned().collect();
                    e[format!("{k}_count")] = json!(n);
                    e[k] = json!(first);
                }
            }
            e
        })
        .collect()
}
