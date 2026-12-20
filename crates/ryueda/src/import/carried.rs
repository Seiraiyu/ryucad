//! The DRC findings an import's source carried (ryueda 22.C, #1552):
//! recorded at import and update, judged on the boards as the import
//! planned them (never the project's, so the user's own findings are
//! never the source's), and marked on every list of findings after.

use super::record::{Carried, Options};
use crate::error::{Code, Result};
use crate::id::Id;

/// The findings of every board `planned` holds for import `name`, as the
/// import writes them, sorted by ID; `None` for an import with no board.
pub fn of_planned(
    session: &crate::session::Session,
    name: &Id,
    m: &super::model::Import,
    opts: &Options,
    planned: &super::write::Planned,
) -> Result<Option<Vec<Carried>>> {
    if m.boards.is_empty() {
        return Ok(None);
    }
    let view = crate::write::proposed_with(session, &planned.writes, &planned.blobs)?;
    let mut out = Vec::new();
    for (n, k) in m.boards.keys().enumerate() {
        let bid = super::write::board_id(name, k, n, opts)?;
        let Some(b) = view.boards.get(&bid) else {
            continue;
        };
        for f in crate::board::drc::check(&view, b)?.findings {
            if f.code == Code::WaiverUnused {
                continue;
            }
            out.push(Carried {
                measured: crate::board::rules::measurement(f.code, &f.details).map(|(v, _)| v),
                id: f.id,
                code: f.code,
                refs: f.refs,
            });
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out.dedup_by(|a, b| a.id == b.id);
    Ok(Some(out))
}

/// What marking one import's findings found.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct Tally {
    /// Carried and still there, no worse.
    pub count: usize,
    /// Carried and gone.
    pub cleared: usize,
    /// Carried and worse.
    pub worse: usize,
}

/// Marks `list` by one record's findings: `from_source: true` where the
/// record holds a finding's ID and it is no worse than recorded,
/// `from_source: false` with `was` where it got worse.
pub fn mark_with(carried: &[Carried], list: &mut [crate::board::drc::Finding]) -> Tally {
    let by_id: std::collections::BTreeMap<&str, &Carried> =
        carried.iter().map(|c| (c.id.as_str(), c)).collect();
    let mut t = Tally::default();
    let mut seen = std::collections::BTreeSet::new();
    for f in list.iter_mut() {
        let Some(c) = by_id.get(f.id.as_str()) else {
            continue;
        };
        seen.insert(f.id.clone());
        let worse = match (
            c.measured,
            crate::board::rules::measurement(f.code, &f.details),
        ) {
            (Some(was), Some((now, larger_worse))) => {
                if larger_worse {
                    now > was
                } else {
                    now < was
                }
            }
            _ => false,
        };
        if worse {
            f.from_source = Some(false);
            f.was = c.measured;
            t.worse += 1;
        } else {
            f.from_source = Some(true);
            t.count += 1;
        }
    }
    t.cleared = carried.iter().filter(|c| !seen.contains(&c.id)).count();
    t
}

/// Marks board `board`'s findings by every import whose record holds
/// findings of that board, each import's tally by name.
pub fn mark(
    p: &crate::project::Project,
    board: &Id,
    list: &mut [crate::board::drc::Finding],
) -> std::collections::BTreeMap<String, Tally> {
    let mut out = std::collections::BTreeMap::new();
    for (name, l) in &p.imports {
        let Ok(r) = &l.item else {
            continue;
        };
        let Some(all) = &r.findings else {
            continue;
        };
        let mine: Vec<Carried> = all
            .iter()
            .filter(|c| crate::board::drc::is_finding_id(&c.id, c.code, board.as_str(), &c.refs))
            .cloned()
            .collect();
        if mine.is_empty() {
            continue;
        }
        out.insert(name.to_string(), mark_with(&mine, list));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::drc::finding;
    use crate::fault::Severity;
    use serde_json::json;

    #[test]
    fn a_carried_finding_is_marked_and_one_worse_is_not() {
        let near = finding(
            Code::DrcEdgeClearance,
            Severity::Error,
            "b",
            vec!["b:P1/1".into()],
            "x".into(),
            json!({"distance_nm": 400_000}),
        );
        let worse = finding(
            Code::DrcEdgeClearance,
            Severity::Error,
            "b",
            vec!["b:P2/1".into()],
            "x".into(),
            json!({"distance_nm": 300_000}),
        );
        let mine = finding(
            Code::DrcClearance,
            Severity::Error,
            "b",
            vec!["b:R1/1".into(), "b:R2/1".into()],
            "x".into(),
            json!({"distance_nm": 1}),
        );
        let carried = vec![
            Carried {
                id: near.id.clone(),
                code: near.code,
                refs: near.refs.clone(),
                measured: Some(400_000),
            },
            Carried {
                id: worse.id.clone(),
                code: worse.code,
                refs: worse.refs.clone(),
                measured: Some(400_000),
            },
            Carried {
                id: "ffffffffffffffff".into(),
                code: Code::DrcEdgeClearance,
                refs: vec!["b:P3/1".into()],
                measured: Some(1),
            },
        ];
        let mut list = vec![near, worse, mine];
        let tally = mark_with(&carried, &mut list);
        assert_eq!(list[0].from_source, Some(true));
        assert_eq!(
            (list[1].from_source, list[1].was),
            (Some(false), Some(400_000))
        );
        assert_eq!((list[2].from_source, list[2].was), (None, None));
        assert_eq!((tally.count, tally.cleared, tally.worse), (1, 1, 1));
        let text = serde_json::to_string(&list[2]).unwrap();
        assert!(!text.contains("from_source"), "{text}");
    }
}
