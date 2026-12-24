//! Design review (design 1144, ryueda 12.F): deterministic checklists
//! over a design (the built-in checks and checklist files), the review
//! brief, and recorded reviews. ryueda never judges a design by a model
//! of its own: a reviewing agent reads the brief, and records what it
//! finds against stable references, which `check` lists until resolved
//! or waived.

pub mod adopt;
pub mod brief;
pub mod checklist;
pub mod checks;
pub mod model;
pub mod near;
pub mod record;

use crate::erc::Finding;
use crate::error::{Code, Result};
use crate::id::Id;
use crate::project::Project;
use crate::session::Session;
use serde_json::{Value, json};

/// Every checklist's findings of design `d` (the built-in checks, then
/// each checklist file in ID order), sorted, and each check's coverage.
/// `near` requirements measure on `board`, and are skipped `no_board`
/// without one (ryueda 22.F).
pub fn checklists(
    p: &Project,
    d: &Id,
    nl: &crate::netlist::Netlist,
    board: Option<&near::BoardView>,
) -> (Vec<Finding>, Vec<Value>) {
    judged(p, d, nl, board, false)
}

/// The findings of the checklists' `near` requirements alone, measured
/// on `board`: what `check` adds to a board's section, so the findings
/// that need no board aren't counted once per board (ryueda 22.F).
pub fn near_findings(
    p: &Project,
    d: &Id,
    nl: &crate::netlist::Netlist,
    board: &near::BoardView,
) -> Vec<Finding> {
    judged(p, d, nl, Some(board), true).0
}

/// Whether any checklist or review rule of the project has a `near`
/// requirement.
pub fn has_near(p: &Project) -> bool {
    rule_sets(p)
        .iter()
        .any(|(_, rules)| rules.iter().any(is_near))
}

fn is_near(r: &crate::rulelang::rule::Rule) -> bool {
    matches!(r.require, crate::rulelang::require::Require::Near { .. })
}

/// Each checklist file's checks as review rules (in ID order), then each
/// layer's review rules as a checklist named by its layer.
fn rule_sets(p: &Project) -> Vec<(String, Vec<crate::rulelang::rule::Rule>)> {
    let mut out = Vec::new();
    for (id, l) in &p.checklists {
        let Ok(c) = &l.item else { continue };
        if l.faults.iter().any(crate::fault::Fault::is_error) {
            continue;
        }
        // A checklist is review rules (ryueda 18.D): the same findings.
        out.push((id.as_str().to_owned(), crate::rulelang::review::as_rules(c)));
    }
    // And each layer's review rules, as a checklist named by its layer
    // (`project`, `lib/<alias>`, `org`); never a person's.
    let layers = crate::rulelang::cache::layers(p, None);
    let mut by_layer: std::collections::BTreeMap<String, Vec<crate::rulelang::rule::Rule>> =
        Default::default();
    for e in &layers.rules {
        if e.rule.when == crate::rulelang::rule::When::Review
            && e.severity != crate::rulelang::rule::Severity::Off
        {
            let mut r = (*e.rule).clone();
            // A library's rules judge its own components and their pins.
            if let Some(l) = &e.implied_libcomp
                && matches!(
                    crate::rulelang::rule::kind_of(&r.select),
                    Some(crate::query::Kind::Component | crate::query::Kind::Pin)
                )
            {
                let implied = crate::query::Query::Libcomp(l.clone());
                r.select = match r.select {
                    crate::query::Query::All(mut v) => {
                        v.push(implied);
                        crate::query::Query::All(v)
                    }
                    q => crate::query::Query::All(vec![q, implied]),
                };
            }
            by_layer.entry(e.layer.prefix()).or_default().push(r);
        }
    }
    out.extend(by_layer);
    out
}

fn judged(
    p: &Project,
    d: &Id,
    nl: &crate::netlist::Netlist,
    board: Option<&near::BoardView>,
    near_only: bool,
) -> (Vec<Finding>, Vec<Value>) {
    let mut m = model::Model::new(p, nl);
    m.board = board;
    let (mut findings, mut coverage) = if near_only {
        (Vec::new(), Vec::new())
    } else {
        let ran = checks::run(d, &m);
        let cov: Vec<Value> = ran.coverage.iter().map(|c| json!(c)).collect();
        (ran.findings, cov)
    };
    for (cid, mut rules) in rule_sets(p) {
        if near_only {
            rules.retain(is_near);
            if rules.is_empty() {
                continue;
            }
        }
        let (f, cov) = crate::rulelang::review::judge_review(d, &m, &cid, &rules);
        findings.extend(f);
        coverage.extend(cov.iter().map(|c| json!(c)));
    }
    findings.sort_by(|a, b| (a.code as u32, &a.refs, &a.id).cmp(&(b.code as u32, &b.refs, &b.id)));
    (findings, coverage)
}

/// `review.checklist.run`: a design's checklists (the project's only
/// design unless named): their findings and what each check judged and
/// skipped.
pub fn checklist_run(
    session: &mut Session,
    design: Option<&str>,
    board: Option<&str>,
) -> Result<Value> {
    let d = crate::netlist::one_design(session.project(), design)?;
    let nl = session.netlist(&d)?;
    let view = match board {
        Some(b) => {
            let bid = crate::board::cmd::find(session.project(), b)?.id.clone();
            Some(near::view(session, &bid)?)
        }
        None => None,
    };
    let (findings, coverage) = checklists(session.project(), &d, &nl, view.as_ref());
    let mut out = json!({
        "design": d,
        "findings": findings,
        "coverage": coverage,
    });
    if let Some(v) = &view {
        out["board"] = json!(format!("board/{}", v.board));
    }
    Ok(out)
}

/// `review.checklist.list`: the built-in checks' codes, and each
/// checklist file with its checks and faults.
pub fn checklist_list(p: &Project) -> Value {
    let builtin: Vec<Value> = record::CODES
        .iter()
        .filter(|c| !matches!(c, Code::ReviewChecklist | Code::ReviewNote))
        .map(|c| json!(c))
        .collect();
    let files: Vec<Value> = p
        .checklists
        .iter()
        .map(|(id, l)| match &l.item {
            Ok(c) => json!({"checklist": id, "path": checklist::path_of(id), "name": c.name,
                            "checks": c.checks.iter().map(|x| &x.id).collect::<Vec<_>>(),
                            "faults": l.faults.iter().map(|f| &f.error).collect::<Vec<_>>()}),
            Err(e) => json!({"checklist": id, "path": checklist::path_of(id), "error": e}),
        })
        .collect();
    // The layers' review rules (ryueda 18.D).
    let layers = crate::rulelang::cache::layers(p, None);
    let rules: Vec<Value> = layers
        .rules
        .iter()
        .filter(|e| e.rule.when == crate::rulelang::rule::When::Review)
        .map(|e| {
            json!({"rule": e.full, "layer": e.layer.prefix(), "what": e.rule.what,
                        "severity": e.severity.as_str(), "path": e.path})
        })
        .collect();
    json!({"builtin": builtin, "checklists": files, "rules": rules})
}
