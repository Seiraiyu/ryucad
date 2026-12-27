//! The rule language (ryueda 18.D, design 1362; question 1893 on design
//! 1360): user rules in layers (organisation, library, project, person),
//! each a `select` (a [`crate::query`] query) and a `require`, judged
//! while a design is drawn, and checklists as review rules.

pub mod cache;
pub mod cmp;
pub mod derive;
pub mod found;
#[doc(hidden)]
pub mod fuzz;
pub mod judge;
pub mod layers;
pub mod pattern;
pub mod require;
pub mod review;
pub mod rule;
pub mod subjects;

pub use found::Found;
pub use judge::judge_one;
pub use layers::{Effective, Layer, Layers};
pub use subjects::{Item, Subjects};

use crate::project::Project;
use rayon::prelude::*;

/// Every rule in effect judged on block `b` as `laid` lays it out: each
/// `design` rule that isn't `off`, in parallel, their findings in rule
/// order, then the built-in correctness rules'. The sheets' scores are
/// [`scored`]'s, from the lint the caller already ran (ryueda 26.A: the
/// rules never lint again, #1892).
pub fn judge_block(
    p: &Project,
    b: &crate::design::BlockFiles,
    laid: &crate::schem::Laid,
    nl: &crate::netlist::Netlist,
    layers: &Layers,
) -> Vec<Found> {
    let stage = crate::profile::stage("rules.subjects");
    let s = Subjects::of(p, b, laid, nl);
    let cx = judge::Cx::new(p, nl);
    drop(stage);
    let stage = crate::profile::stage("rules.judge");
    let first_sheet = laid
        .outcome
        .layout
        .sheets
        .keys()
        .next()
        .cloned()
        .unwrap_or_default();
    let mut found: Vec<Found> = layers
        .rules
        .par_iter()
        .filter(|e| e.rule.when == rule::When::Design && e.severity != rule::Severity::Off)
        .map(|e| judge::judge_in(&s, &cx, e))
        .collect::<Vec<_>>()
        .into_iter()
        .flatten()
        .map(|mut f| {
            if f.sheet.is_empty() {
                f.sheet = first_sheet.clone();
            }
            f
        })
        .collect();
    drop(stage);
    let stage = crate::profile::stage("rules.correct");
    let prefs = crate::lint::prefs(p);
    // The built-in correctness rules (ryueda 18.E).
    let cxing = crate::profile::stage("rules.correct.cx");
    let ccx = crate::correct::Cx::new(p, nl, &cx.m, Some(laid));
    drop(cxing);
    found.extend(
        crate::correct::judge_block(&s, &ccx, b, &prefs)
            .into_iter()
            .map(|mut f| {
                if f.sheet.is_empty() {
                    f.sheet = first_sheet.clone();
                }
                f
            }),
    );
    drop(stage);
    found
}

/// The sheets' scores with the rules' findings: the lint's own `lint`
/// scores (from the `lint_with` the caller ran under the project's lint
/// preferences), each sheet's penalty grown by its findings' points but a
/// personal rule's.
pub fn scored(mut lint: Vec<ryusch::lint::Score>, found: &[Found]) -> Vec<ryusch::lint::Score> {
    for sc in &mut lint {
        let points: i64 = found
            .iter()
            .filter(|f| f.sheet == sc.sheet && f.severity != rule::Severity::Preference)
            .map(|f| f.points)
            .sum();
        sc.penalty += points;
        sc.score = (100 - sc.penalty).clamp(0, 100) as u32;
    }
    lint
}

/// The design a block is judged in: the first, by ID, whose root reaches
/// it.
pub fn design_of(p: &Project, b: &crate::id::Id) -> Option<crate::id::Id> {
    p.conn.designs.iter().find_map(|(id, d)| {
        let root = &d.item.as_ref().ok()?.root;
        p.conn.reached(root).contains(&b).then(|| id.clone())
    })
}

/// Block `b`'s rule findings (see [`judge_block`]; scores are
/// [`scored`]'s), judged in the design that reaches it (with no
/// netlist, and so no electrical findings, when none does or it doesn't
/// flatten); `personal` is the person's rules (`None` for `check`).
pub fn block_findings(
    p: &Project,
    b: &crate::design::BlockFiles,
    laid: &crate::schem::Laid,
    personal: Option<&serde_json::Value>,
) -> Vec<Found> {
    let stage = crate::profile::stage("rules.layers");
    let layers = cache::layers(p, personal);
    drop(stage);
    block_findings_with(p, b, laid, &layers)
}

/// [`block_findings`] under rules already read.
pub fn block_findings_with(
    p: &Project,
    b: &crate::design::BlockFiles,
    laid: &crate::schem::Laid,
    layers: &Layers,
) -> Vec<Found> {
    let nl = design_of(p, &b.id).and_then(|d| crate::netlist::flattened(p, &d).ok());
    let empty;
    let nl = match &nl {
        Some(n) => n.as_ref(),
        None => {
            empty = crate::netlist::Netlist {
                design: b.id.clone(),
                root: b.id.clone(),
                occurrences: Vec::new(),
                nets: Vec::new(),
                ties: Vec::new(),
            };
            &empty
        }
    };
    judge_block(p, b, laid, nl, layers)
}

/// A finding as describe, scene and the layout answers list it, beside
/// the lint's: `source: rule`.
pub fn finding_json(f: &Found) -> serde_json::Value {
    let mut v = serde_json::to_value(f).unwrap_or_default();
    v["source"] = serde_json::json!("rule");
    v
}

/// Block `b`'s rule findings as `check` reports them: an error rule's
/// finding is an error, a mandatory rule's always one (`lint_mandatory`),
/// others `lint_rule` warnings; never a person's rules.
pub fn check_faults(
    p: &Project,
    b: &crate::design::BlockFiles,
    laid: &crate::schem::Laid,
    path: &str,
) -> Vec<crate::fault::Fault> {
    use crate::error::Code;
    use crate::fault::Fault;
    let layers = cache::layers(p, None);
    let found = block_findings_with(p, b, laid, &layers);
    found
        .into_iter()
        .filter_map(|f| {
            if crate::correct::rule(&f.code).is_some() {
                // A correctness finding is its own code; the parts cache's
                // supply codes and ERC's pin_unconnected already say what
                // sch_part_sourcing and a pin on no net would.
                if f.code == "sch_part_sourcing" || f.details["no_net"] == true {
                    return None;
                }
                let code: Code = serde_json::from_value(serde_json::json!(f.code)).ok()?;
                let fault = match f.severity {
                    rule::Severity::Error => Fault::error(code, f.message.clone()),
                    _ => Fault::warning(code, f.message.clone()),
                };
                let mut fault = fault
                    .with("path", path)
                    .with("refs", &f.refs)
                    .with("block", &b.id)
                    .with("sheet", &f.sheet);
                if let Some(d) = f.details.as_object() {
                    for (k, v) in d {
                        fault = fault.with(k, v);
                    }
                }
                return Some(fault);
            }
            let full = f.details["rule"].as_str().unwrap_or_default().to_owned();
            let mandatory = layers.get(&full).is_some_and(|e| {
                e.rule.mandatory && matches!(e.layer, Layer::Org | Layer::Library(_))
            });
            let fault = match (mandatory, f.severity) {
                (true, _) => Fault::error(Code::LintMandatory, f.message.clone()),
                (false, rule::Severity::Error) => Fault::error(Code::LintRule, f.message.clone()),
                _ => Fault::warning(Code::LintRule, f.message.clone()),
            };
            let fault = fault
                .with("path", path)
                .with("rule", &full)
                .with("layer", &f.details["layer"])
                .with("code", &f.code)
                .with("refs", &f.refs)
                .with("block", &b.id)
                .with("sheet", &f.sheet);
            Some(fault)
        })
        .collect()
}

/// The faults of the rules in effect (`rule_invalid`, and settings
/// `lint.json` can't make) and of files in `rules/` that aren't rules:
/// `check`'s, once per project.
pub fn project_faults(p: &Project) -> Vec<crate::fault::Fault> {
    let mut out = p.rule_faults.clone();
    out.extend(cache::layers(p, None).faults.iter().cloned());
    out
}
