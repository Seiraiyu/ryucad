//! Design review (design 1144, ryueda 12.F): deterministic checklists
//! over a design (the built-in checks and checklist files), the review
//! brief, and recorded reviews. ryueda never judges a design by a model
//! of its own: a reviewing agent reads the brief, and records what it
//! finds against stable references, which `check` lists until resolved
//! or waived.

pub mod brief;
pub mod checklist;
pub mod checks;
pub mod model;
pub mod record;

use crate::erc::Finding;
use crate::error::Result;
use crate::id::Id;
use crate::project::Project;
use crate::session::Session;
use serde_json::{Value, json};

/// Every checklist's findings of design `d` (the built-in checks, then
/// each checklist file in ID order), sorted, and each check's coverage.
pub fn checklists(p: &Project, d: &Id, nl: &crate::netlist::Netlist) -> (Vec<Finding>, Vec<Value>) {
    let m = model::Model::new(p, nl);
    let ran = checks::run(d, &m);
    let mut findings = ran.findings;
    let mut coverage: Vec<Value> = ran.coverage.iter().map(|c| json!(c)).collect();
    for (id, l) in &p.checklists {
        let Ok(c) = &l.item else { continue };
        if l.faults.iter().any(crate::fault::Fault::is_error) {
            continue;
        }
        let (f, cov) = checklist::run(d, &m, id, c);
        findings.extend(f);
        coverage.extend(cov.iter().map(|c| json!(c)));
    }
    findings.sort_by(|a, b| (a.code as u32, &a.refs, &a.id).cmp(&(b.code as u32, &b.refs, &b.id)));
    (findings, coverage)
}

/// `review.checklist.run`: a design's checklists (the project's only
/// design unless named): their findings and what each check judged and
/// skipped.
pub fn checklist_run(session: &mut Session, design: Option<&str>) -> Result<Value> {
    let d = crate::netlist::one_design(session.project(), design)?;
    let nl = session.netlist(&d)?;
    let (findings, coverage) = checklists(session.project(), &d, &nl);
    Ok(json!({
        "design": d,
        "findings": findings,
        "coverage": coverage,
    }))
}

/// `review.checklist.list`: the built-in checks' codes, and each
/// checklist file with its checks and faults.
pub fn checklist_list(p: &Project) -> Value {
    let builtin: Vec<Value> = record::CODES[..9].iter().map(|c| json!(c)).collect();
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
    json!({"builtin": builtin, "checklists": files})
}
