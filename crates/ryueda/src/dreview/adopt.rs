//! A check's finding found by its ID (ryueda 22.F, #1554): what a review
//! adopts with `review record finding --from`, and the findings reported
//! now that an adopted one is read against. It searches the design's
//! ERC, the review's built-in checks and checklists, with a board its
//! DRC, SI and PI, and the design's testbenches, those only when asked
//! to run them or when a cache holds their run.

use crate::error::{Code, Result};
use crate::fault::Severity;
use crate::id::Id;
use crate::session::Session;
use serde_json::Value;
use std::collections::BTreeSet;

/// A finding a check reports now: which check, and what it says.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    /// `erc`, `review` (the built-in checks and checklists), `drc`,
    /// `si`, `pi` or `sim`.
    pub check: &'static str,
    pub id: String,
    pub code: Code,
    pub severity: Severity,
    pub refs: Vec<String>,
    pub message: String,
}

/// What the checks report now for `design`, with `board`'s, and which
/// testbenches were read (run, or found in a cache).
pub struct Reported {
    pub found: Vec<Found>,
    /// Whether every testbench of the design was read, so a `sim:`
    /// finding missing from `found` is one they no longer report.
    pub sims_read: bool,
}

/// The board a review reads beside `design`: `given`, or the project's
/// one board when it has exactly one, else none.
pub fn board_of(p: &crate::project::Project, given: Option<&str>) -> Result<Option<Id>> {
    match given {
        Some(b) => Ok(Some(crate::board::cmd::find(p, b)?.id.clone())),
        None if p.boards.len() == 1 => Ok(p.boards.keys().next().cloned()),
        None => Ok(None),
    }
}

fn of_value(check: &'static str, v: &Value) -> Option<Found> {
    Some(Found {
        check,
        id: v["id"].as_str()?.to_owned(),
        code: serde_json::from_value(v["code"].clone()).ok()?,
        severity: serde_json::from_value(v["severity"].clone()).ok()?,
        refs: serde_json::from_value(v["refs"].clone()).unwrap_or_default(),
        message: v["message"].as_str().unwrap_or_default().to_owned(),
    })
}

fn of<T: serde::Serialize>(check: &'static str, list: &[T]) -> impl Iterator<Item = Found> {
    list.iter()
        .filter_map(move |f| of_value(check, &serde_json::to_value(f).ok()?))
}

/// Everything the checks report now for `design` (and `board`); the
/// testbenches run when `sims`, else read from the caches alone.
pub fn reported(
    session: &mut Session,
    design: &Id,
    board: Option<&Id>,
    sims: bool,
) -> Result<Reported> {
    let p = session.project();
    let mut found: Vec<Found> = of("erc", &crate::erc::check_design(p, design)?).collect();
    let nl = session.netlist(design)?;
    let view = match board {
        Some(bid) => Some(super::near::view(session, bid)?),
        None => None,
    };
    let (review, _) = super::checklists(session.project(), design, &nl, view.as_ref());
    found.extend(of("review", &review));
    if let Some(bid) = board {
        let check = session.board_check(bid)?;
        // Those past DRC's cap too (#2853): one the cap cut is still
        // reported, and can be adopted.
        let all = check.uncapped();
        let all: Vec<&crate::board::drc::Finding> = all.iter().map(|f| &**f).collect();
        found.extend(of("drc", &all));
        found.extend(of("si", &crate::si::cmd::findings(session, bid)?));
        found.extend(of("pi", &crate::board::picmd::findings(session, bid)?));
    }
    let benches: Vec<Id> = session
        .project()
        .sims
        .iter()
        .filter(|(_, l)| l.item.as_ref().is_ok_and(|b| b.design == *design))
        .map(|(id, _)| id.clone())
        .collect();
    let mut sims_read = true;
    let ask = crate::sim::run::Ask {
        brief: true,
        files: false,
        suggest: false,
    };
    for b in benches {
        let run = if sims {
            Some(crate::sim::run::run_in(
                session,
                b.as_str(),
                &ryu_session::job::Job::default(),
            )?)
        } else {
            crate::sim::run::cached_in(session, b.as_str())?
        };
        match run {
            Some(r) => {
                let a = r.answer(session.project(), ask);
                found.extend(
                    a["findings"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|f| of_value("sim", f)),
                );
            }
            None => sims_read = false,
        }
    }
    Ok(Reported { found, sims_read })
}

impl Reported {
    /// The finding `id` reports, when one does.
    pub fn get(&self, id: &str) -> Option<&Found> {
        self.found.iter().find(|f| f.id == id)
    }

    /// The `(check, id)` pairs reported now.
    pub fn pairs(&self) -> BTreeSet<(String, String)> {
        self.found
            .iter()
            .map(|f| (f.check.to_owned(), f.id.clone()))
            .collect()
    }
}

/// The finding `id` a check reports now for `design` (and `board`), or
/// none. A `sim:` ID is looked for in the testbenches' runs: run when
/// `sims`, else only a cached run's.
pub fn lookup(
    session: &mut Session,
    design: &Id,
    board: Option<&Id>,
    id: &str,
    sims: bool,
) -> Result<Option<Found>> {
    Ok(reported(session, design, board, sims)?.get(id).cloned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> (tempfile::TempDir, Session, Id) {
        let (d, p) = crate::netlist::tests::project(&[]);
        let design = p.conn.designs.keys().next().unwrap().clone();
        (d, Session::open(&p.root).unwrap(), design)
    }

    #[test]
    fn an_erc_finding_is_found_by_its_id_and_an_unknown_one_isnt() {
        let (_d, mut s, design) = session();
        let erc = crate::erc::check_design(s.project(), &design).unwrap();
        let f = erc.first().expect("the fixture has an ERC finding");
        let found = lookup(&mut s, &design, None, &f.id, false)
            .unwrap()
            .unwrap();
        assert_eq!(found.check, "erc");
        assert_eq!(
            (&found.code, &found.refs, &found.message),
            (&f.code, &f.refs, &f.message)
        );
        assert_eq!(
            lookup(&mut s, &design, None, "0123456789abcdef", false).unwrap(),
            None
        );
    }

    #[test]
    fn a_sim_id_isnt_found_without_its_run() {
        let (_d, mut s, design) = session();
        assert_eq!(
            lookup(&mut s, &design, None, "sim:i2c:rise", false).unwrap(),
            None
        );
        let r = reported(&mut s, &design, None, false).unwrap();
        assert!(r.pairs().iter().all(|(c, _)| c != "sim"));
    }
}
