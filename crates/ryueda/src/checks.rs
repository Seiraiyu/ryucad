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
use std::sync::Arc;

/// One board's delta: the board, its findings before the write (the dry
/// run's own, shared), the findings the write added, and the answer's
/// entry (`{board, revision, drc, lint}`).
pub struct BoardDelta {
    pub board: crate::id::Id,
    pub before: Vec<Arc<Finding>>,
    pub added: Vec<Finding>,
    pub json: Value,
}

/// Each board whose state the write's dry run put aside (every board
/// whose key the write moved), with its delta, in board order. Empty
/// outside a dry run. The findings before are the dry run's, shared, and
/// only those the write added are cloned, once (ryueda 21.D: cloning
/// every finding before and after, and judging the delta twice, was
/// 112-117 ms of a scale-board write).
pub fn boards(session: &mut Session) -> Vec<BoardDelta> {
    let _s = crate::profile::stage("checks.boards");
    let gathering = crate::profile::stage("checks.befores");
    let mut befores: Vec<(crate::id::Id, Vec<Arc<Finding>>)> = match session.dry_before() {
        Some((_, lives)) => lives
            .into_iter()
            .map(|(i, f)| (i.clone(), f.to_vec()))
            .collect(),
        None => return Vec::new(),
    };
    // A board only documents were written under kept its state: what it
    // finds now it found before (ryueda 20.E), so its delta is empty.
    for id in session.dry_same() {
        if let Ok(c) = session.board_check(&id) {
            befores.push((id, c.uncapped()));
        }
    }
    drop(gathering);
    let mut out = Vec::new();
    for (id, before) in befores {
        // A board the write deleted has nothing to say.
        if !session.project().boards.contains_key(&id) {
            continue;
        }
        let revision = session
            .project()
            .boards
            .get(&id)
            .map(|b| b.revision.clone());
        let (added, drc) = match session.board_check(&id) {
            Ok(c) => {
                let sets = crate::profile::stage("checks.sets");
                let was: BTreeSet<&str> = before.iter().map(|f| f.id.as_str()).collect();
                // Both sides past the cap too (#1358): a finding the cap
                // cut before and lists now wasn't added, and one it cuts
                // now wasn't removed.
                let all = c.uncapped();
                let is: BTreeSet<&str> = all.iter().map(|f| f.id.as_str()).collect();
                let removed: Vec<&str> = was.iter().copied().filter(|i| !is.contains(i)).collect();
                let mut added: Vec<Finding> = c
                    .findings
                    .iter()
                    .filter(|f| !was.contains(f.id.as_str()))
                    .cloned()
                    .collect();
                drop(sets);
                let answering = crate::profile::stage("checks.json");
                // A brief answer shows the added without their fixes.
                let brief = (!session.batching && session.brief)
                    .then(|| drc::delta_json(&c, &added, &removed, true));
                // ryueda 16.B: the guard's refusal shows these, fixes and all.
                drc::with_fixes(&c, id.as_str(), &mut added);
                // A batch's op: the end state is checked once (ryueda 15.B).
                let drc = if session.batching {
                    Value::Null
                } else {
                    brief.unwrap_or_else(|| drc::delta_json(&c, &added, &removed, false))
                };
                drop(answering);
                (added, drc)
            }
            Err(e) if !session.batching => (Vec::new(), json!({"error": e})),
            Err(_) => (Vec::new(), Value::Null),
        };
        let lint = lint(session, &id);
        out.push(BoardDelta {
            json: json!({"board": format!("board/{id}"), "revision": revision, "drc": drc,
                         "lint": lint}),
            board: id,
            before,
            added,
        });
    }
    out.sort_by(|a, b| a.board.cmp(&b.board));
    out
}

/// What the write did to `id`'s lint (ryueda 16.H): `{score, delta,
/// added, removed}`, judged from the dry run's lint before; `null` in a
/// batch's op, whose end state is judged once, and for a board that
/// can't be checked.
fn lint(session: &mut Session, id: &crate::id::Id) -> Value {
    if session.batching {
        return Value::Null;
    }
    let _s = crate::profile::stage("lint.delta");
    let Ok(c) = session.board_check(id) else {
        return Value::Null;
    };
    let prefs = crate::board::lint::prefs(&session.project().boards[id]);
    let now = crate::board::lint::Sums::of(&c, &prefs);
    // A board only documents were written under lints as it did.
    now.since(Some(session.dry_lint(id).unwrap_or(&now)), session.brief)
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A write's board deltas share the findings before and clone only
    /// those it added (ryueda 21.D: every finding cloned twice, and the
    /// delta judged twice, was 112-117 ms of a scale-board write).
    /// One write judges its board once (ryueda 23.E, #1769): the write's
    /// checks step and the delta read the kept check, carried, and
    /// nothing builds a check from nothing.
    #[test]
    fn a_write_judges_its_board_once() {
        let (_d, mut s) = crate::board::shapes::tests::session_with_via_in_pour();
        let b = crate::id::Id::parse("b", "board").unwrap();
        let before = drc::now(&mut s, &b);
        let fresh = drc::FRESH.with(|c| c.get());
        let path = "boards/b/vias/v1.json";
        let mut v: Value = serde_json::from_slice(&s.files()[path]).unwrap();
        v["at"][0] = json!(v["at"][0].as_i64().unwrap() + 100_000);
        s.begin_dry();
        let mut w = crate::write::Writes::default();
        w.0.push((path.into(), Some(crate::canonical::to_string(&v))));
        crate::write::commit(&mut s, "via", w).unwrap();
        let out = boards(&mut s);
        assert_eq!(out.len(), 1, "the board is put aside");
        let d = drc::delta(&mut s, &b, before);
        assert!(d.get("error").is_none(), "{d}");
        assert_eq!(
            drc::FRESH.with(|c| c.get()) - fresh,
            0,
            "the write's checks carry the kept check"
        );
    }

    #[test]
    fn a_writes_board_deltas_clone_only_what_it_added() {
        let (_d, mut s) = crate::board::shapes::tests::session_with_via_in_pour();
        let b = crate::id::Id::parse("b", "board").unwrap();
        let had = s.board_check(&b).unwrap().findings.len();
        assert!(had > 0, "the board has findings to clone");
        s.begin_dry();
        let mut w = crate::write::Writes::default();
        w.0.push((
            "erc.json".into(),
            Some(crate::validate::tests::erc("warning")),
        ));
        crate::write::commit(&mut s, "erc", w).unwrap();
        let _ = s.board_check(&b).unwrap();
        let before = drc::CLONES.with(|c| c.get());
        let out = boards(&mut s);
        let cloned = drc::CLONES.with(|c| c.get()) - before;
        let added: usize = out.iter().map(|d| d.added.len()).sum();
        assert_eq!(out.len(), 1, "the board is put aside");
        assert!(
            cloned <= added,
            "{cloned} clones for {added} added of {had}"
        );
        s.end_dry();
    }
}
