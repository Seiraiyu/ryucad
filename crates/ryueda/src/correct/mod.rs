//! The built-in correctness rules (ryueda 18.E, design 1362 phase 10):
//! twelve judgements of a design's electrical sense, made over the
//! flattened netlist and its levels while the design is drawn. Each is a
//! ryu-doc code with what, why, fix and evidence; `lint.json` weighs and
//! sets them by code as it does ryusch's. Every rule skips DNP and
//! footprint-only parts as subjects.

pub mod review;
pub mod rules;

use crate::dreview::model::Model;
use crate::rulelang::found::Found;
use crate::rulelang::rule::Severity as RuleSeverity;
use crate::rulelang::subjects::Subjects;
use ryusch::lint::{Prefs, Rule, Severity};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// How far under an input's high threshold a driver's level may sit
/// before it's a mismatch: ten percent of the threshold.
pub const LEVEL_MARGIN: f64 = 0.10;
/// How far over an input's limit a level may sit before it's an
/// overvoltage (the absolute maximum's usual `VDD + 0.3 V`).
pub const OVERVOLTAGE_MARGIN_V: f64 = 0.3;
/// A capacitor's rating over the voltage across it, at least.
pub const CAP_RATING_FACTOR: f64 = 1.5;
/// A resistor's dissipation over its rating, at most.
pub const RESISTOR_POWER_FACTOR: f64 = 0.5;

pub const RULES: [Rule; 12] = rules::RULES;

/// Review's built-in checks each correctness rule answers for: the
/// review brief reports them under these codes (design 1362), so a
/// recorded review's finding IDs stay what they were.
pub const REVIEW_ALIASES: [(&str, &str); 4] = [
    ("sch_decoupling_missing", "review_regulator_caps"),
    ("sch_connector_unprotected", "review_connector_esd"),
    ("sch_input_floating", "review_unused_input"),
    ("sch_pull_missing", "review_bus_pullup"),
];

/// The review codes correctness rule `code` answers for.
pub fn review_codes(code: &str) -> Vec<&'static str> {
    REVIEW_ALIASES
        .iter()
        .filter(|(c, _)| *c == code)
        .map(|(_, r)| *r)
        .collect()
}

/// The rules whose default severity isn't warning.
pub const DEFAULTS: [(&str, Severity); 4] = [
    ("sch_input_floating", Severity::Error),
    ("sch_input_overvoltage", Severity::Error),
    ("sch_regulator_input", Severity::Error),
    ("sch_testpoint_missing", Severity::Off),
];

/// The correctness rule with code `code`.
pub fn rule(code: &str) -> Option<&'static Rule> {
    RULES.iter().find(|r| r.code == code)
}

/// A correctness rule's severity: the project's setting, else its default.
pub fn severity(prefs: &Prefs, code: &str) -> Severity {
    match prefs.severity.get(code) {
        Some(s) => *s,
        None => DEFAULTS
            .iter()
            .find(|(c, _)| *c == code)
            .map_or(Severity::Warning, |(_, s)| *s),
    }
}

/// A correctness rule's weight: the project's, else its default.
pub fn weight(prefs: &Prefs, code: &str) -> i64 {
    prefs
        .weights
        .get(code)
        .copied()
        .unwrap_or_else(|| rule(code).map_or(0, |r| r.weight))
}

/// One judgement, design-wide: the occurrence it is about (its component),
/// the pins by index, a message and details.
#[derive(Clone, Debug)]
pub struct Hit {
    pub code: &'static str,
    pub occ: usize,
    pub pins: Vec<usize>,
    /// Other occurrences it names (a driver, a capacitor).
    pub also: Vec<usize>,
    pub message: String,
    pub details: Value,
}

/// What the judges read.
pub struct Cx<'a> {
    pub p: &'a crate::project::Project,
    pub nl: &'a crate::netlist::Netlist,
    pub m: &'a Model<'a>,
    pub laid: Option<&'a crate::schem::Laid>,
    /// Each occurrence's DNP mark.
    pub absent: Vec<bool>,
    /// Each occurrence's footprint-only mark.
    pub footprint_only: Vec<bool>,
    /// The standards this project's names are held to (its own library's,
    /// else the organisation's, else the built-in ones).
    pub standards: crate::standards::Standards,
    /// Supply's findings from what this machine has kept (no fetching),
    /// read only while `sch_part_sourcing` is on.
    pub supply: Vec<Value>,
}

impl<'a> Cx<'a> {
    pub fn new(
        p: &'a crate::project::Project,
        nl: &'a crate::netlist::Netlist,
        m: &'a Model<'a>,
        laid: Option<&'a crate::schem::Laid>,
    ) -> Cx<'a> {
        let absent = nl
            .occurrences
            .iter()
            .map(|o| crate::conn::dnp(p, o))
            .collect();
        let footprint_only = nl
            .occurrences
            .iter()
            .map(|o| crate::conn::footprint_only(p, o))
            .collect();
        let standards = p
            .standards_for(crate::project::SELF)
            .map(|(s, _)| s)
            .unwrap_or_default();
        let supply = if severity(&crate::lint::prefs(p), "sch_part_sourcing") == Severity::Off {
            Vec::new()
        } else {
            let _s = crate::profile::stage("correct.supply");
            let cats = {
                let _c = crate::profile::stage("correct.supply.catalogues");
                crate::parts::Catalogues::here()
            };
            cats.and_then(|cats| crate::supply::findings(p, &cats))
                .unwrap_or_default()
        };
        Cx {
            p,
            nl,
            m,
            laid,
            absent,
            footprint_only,
            standards,
            supply,
        }
    }

    /// Whether occurrence `o` is a subject (not DNP, not footprint-only).
    pub fn subject(&self, o: usize) -> bool {
        !self.absent[o] && !self.footprint_only[o]
    }
}

/// Every rule that is on, judged over the design.
pub fn hits(cx: &Cx, prefs: &Prefs) -> Vec<Hit> {
    rules::all(cx)
        .into_iter()
        .filter(|h| severity(prefs, h.code) != Severity::Off)
        .collect()
}

/// The hits on block `b`'s occurrences as rule findings on its sheets:
/// each names the component (and its pins) by block key, on the sheet
/// that draws it, and costs that sheet the rule's weight.
pub fn judge_block(
    s: &Subjects,
    cx: &Cx,
    b: &crate::design::BlockFiles,
    prefs: &Prefs,
) -> Vec<Found> {
    // Occurrence -> the block item that draws it.
    let mut item_of: BTreeMap<usize, usize> = BTreeMap::new();
    for (i, it) in s.items.iter().enumerate() {
        if it.kind == Some(crate::query::Kind::Component) {
            for o in &it.occurrences {
                item_of.insert(*o, i);
            }
        }
    }
    let mut out = Vec::new();
    for h in hits(cx, prefs) {
        if cx.nl.occurrences[h.occ].block != b.id {
            continue;
        }
        let Some(&i) = item_of.get(&h.occ) else {
            continue;
        };
        let it = &s.items[i];
        let r = rule(h.code).expect("a correctness code");
        let occ = &cx.nl.occurrences[h.occ];
        let mut refs = vec![it.key.clone()];
        refs.extend(
            h.pins
                .iter()
                .map(|&k| format!("{}/{}", it.key, occ.pins[k].number)),
        );
        let mut details = h.details.clone();
        if !details.is_object() {
            details = json!({});
        }
        details["occurrence"] = json!(occ.reference);
        details["block"] = json!(b.id);
        let sev = match severity(prefs, h.code) {
            Severity::Error => RuleSeverity::Error,
            _ => RuleSeverity::Warning,
        };
        out.push(Found {
            code: h.code.to_owned(),
            sheet: it.sheet.clone().unwrap_or_default(),
            message: h.message.clone(),
            refs,
            details,
            points: weight(prefs, h.code),
            severity: sev,
            what: r.what.to_owned(),
            why: r.why.to_owned(),
            fix: r.fix.to_owned(),
            fixes: Vec::new(),
        });
    }
    out
}
