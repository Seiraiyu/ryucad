//! The board drawing lint (ryueda 20.E, design 1357 phase 9): ryucad's
//! drawing rules where they apply and the board's own, each finding a
//! fault with its points, its sheet and `fixes` (op batches `board
//! document edit` takes), and each sheet's score, 100 less its findings'
//! points. Weights and severities are the project's `lint.json`'s.

use super::build::{Built, Inputs};
use super::{AnnType, Document, Key};
use crate::error::{Code, Error};
use crate::fault::{Fault, Severity};
use ryusch::lint::{Prefs, Rule};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const fn r(
    code: &'static str,
    weight: i64,
    unit: &'static str,
    what: &'static str,
    why: &'static str,
    fix: &'static str,
) -> Rule {
    Rule {
        code,
        weight,
        unit,
        what,
        why,
        fix,
        evidence: "design 1357; ryucad's drawing lint (design 417)",
    }
}

pub const RULES: [Rule; 11] = [
    r(
        "dwg_view_overlap",
        10,
        "a pair of views",
        "Two views' boxes overlap on a sheet.",
        "A reader can't tell which lines are whose.",
        "Move one view clear: the fix moves the second right of the first.",
    ),
    r(
        "dwg_outside",
        5,
        "an annotation or view",
        "Something drawn past the sheet's drawing area or into its title block.",
        "It is cut off when printed, or hides the title block.",
        "Move it inside: the fix moves it by what is outside.",
    ),
    r(
        "dwg_text_overlap",
        3,
        "a pair of annotations",
        "Two annotations' texts or tables overlap.",
        "Overlapping text can't be read.",
        "Move one clear: the fix moves the second below the first.",
    ),
    r(
        "dwg_dimension_crossing",
        3,
        "a pair of dimensions",
        "Two dimensions' lines cross.",
        "Crossed dimension lines are read as the wrong extent.",
        "Stack them: the fix doubles the second's offset.",
    ),
    r(
        "dwg_overall_undimensioned",
        10,
        "an extent",
        "A fabrication document whose outline has no overall dimension in x or y.",
        "The fabricator can't check the board's size.",
        "Add the dimension: the fix adds a linear dimension of the outline's extent.",
    ),
    r(
        "dwg_drill_table_missing",
        10,
        "a document",
        "A fabrication document of a drilled board with no drill table.",
        "Drill marks have no sizes.",
        "Add the drill table.",
    ),
    r(
        "dwg_stackup_missing",
        5,
        "a document",
        "A fabrication document of a board with more than two layers and no stackup table.",
        "The fabricator can't build the layers in order.",
        "Add the stackup table.",
    ),
    r(
        "dwg_bottom_view_missing",
        10,
        "a document",
        "An assembly document of a board with parts on the bottom and no bottom view.",
        "The bottom's parts aren't shown.",
        "Add a view from the bottom.",
    ),
    r(
        "dwg_bom_missing",
        10,
        "a document",
        "An assembly document with no BOM table.",
        "The assembler can't tell what goes where.",
        "Add the BOM table.",
    ),
    r(
        "dwg_part_number_missing",
        3,
        "a document",
        "An assembly document whose BOM table has fitted parts with no part number.",
        "The assembler can't tell which part to buy and fit.",
        "Give each part its manufacturer's part number: `ryueda parts` finds one and `ryueda libcomp edit` writes it on the library component.",
    ),
    r(
        "dwg_field_missing",
        2,
        "a field",
        "A note's {field} the document doesn't fill.",
        "The note prints `{field}?`.",
        "Set the field: the fix sets a common value to confirm, where there is one.",
    ),
];

pub fn rule(code: &str) -> Option<&'static Rule> {
    RULES.iter().find(|r| r.code == code)
}

/// What a document's lint found.
#[derive(Clone, Debug, Default)]
pub struct Linted {
    pub findings: Vec<Fault>,
    /// Each sheet's score by key.
    pub scores: BTreeMap<String, i64>,
}

/// One finding before preferences: its rule, sheet, message, details and
/// fixes.
pub(crate) struct Raw {
    pub code: &'static str,
    pub sheet: Key,
    pub message: String,
    pub details: Vec<(&'static str, Value)>,
    pub fixes: Vec<Value>,
}

/// Values an engineer would know by heart that a fix may set a field to
/// (its message says to confirm them).
const KNOWN: [(&str, &str); 5] = [
    ("class", "2"),
    ("finish", "ENIG"),
    ("material", "FR-4"),
    ("mask_colour", "GREEN"),
    ("silk_colour", "WHITE"),
];

/// `doc`'s findings over what `built` made of it.
pub fn run(document: &str, doc: &Document, inp: &Inputs, built: &Built, prefs: &Prefs) -> Linted {
    let mut raw = Vec::new();
    fields(doc, inp, &mut raw);
    super::lint_rules::shared(doc, inp, built, &mut raw);
    super::lint_rules::board(doc, inp, &mut raw);
    let mut out = Linted::default();
    for s in &built.sheets {
        out.scores.insert(s.key.to_string(), 100);
    }
    for f in raw {
        let severity = match prefs.severity(f.code).0 {
            ryusch::lint::Severity::Off => continue,
            ryusch::lint::Severity::Warning => Severity::Warning,
            ryusch::lint::Severity::Error => Severity::Error,
        };
        let points = prefs
            .weights
            .get(f.code)
            .copied()
            .unwrap_or_else(|| rule(f.code).map_or(0, |r| r.weight));
        let code: Code = serde_json::from_value(json!(f.code)).expect("dwg codes are codes");
        let mut e = Error::new(code, f.message)
            .with("board", inp.board.as_str())
            .with("document", document)
            .with("sheet", f.sheet.to_string());
        for (k, v) in f.details {
            e = e.with(k, v);
        }
        let e = e
            .with("lint", true)
            .with("points", points)
            .with("fixes", &f.fixes);
        if let Some(s) = out.scores.get_mut(&f.sheet.to_string()) {
            *s = (*s - points).max(0);
        }
        out.findings.push(Fault { severity, error: e });
    }
    out
}

/// Every board document's build and lint findings, for `check`: built
/// through the session, as `board document show` builds them. A document
/// that doesn't read is its board's fault already, and is passed over.
pub fn faults(session: &mut crate::session::Session) -> Vec<Fault> {
    let prefs = crate::lint::prefs(session.project());
    let boards: Vec<(String, Vec<String>)> = session
        .project()
        .boards
        .iter()
        .filter(|(_, b)| !b.documents.is_empty())
        .map(|(b, f)| {
            (
                b.to_string(),
                f.documents.keys().map(ToString::to_string).collect(),
            )
        })
        .collect();
    let mut out = Vec::new();
    for (b, docs) in boards {
        for d in docs {
            let Ok((_, did, doc, inp, built)) = super::cmd::built(session, &b, &d) else {
                continue;
            };
            let l = run(did.as_str(), &doc, &inp, &built, &prefs);
            for f in built.findings.iter().cloned() {
                out.push(f.with("board", b.as_str()).with("document", did.as_str()));
            }
            out.extend(l.findings);
        }
    }
    out
}

/// `dwg_field_missing`: each note's field the document doesn't fill.
fn fields(doc: &Document, inp: &Inputs, out: &mut Vec<Raw>) {
    let builtins = super::notes::builtins(&inp.file.name, doc.unit());
    for (k, a) in doc
        .annotations
        .iter()
        .filter(|(_, a)| a.kind == AnnType::Note)
    {
        let Some(sheet) = doc.sheet_of(a) else {
            continue;
        };
        let text = match (&a.text, &a.template) {
            (Some(t), _) => t.clone(),
            (None, Some(n)) => match super::notes::template(n) {
                Some(t) => t.to_owned(),
                None => continue,
            },
            (None, None) => continue,
        };
        let missing: std::collections::BTreeSet<String> =
            super::notes::fill(&text, &doc.fields, &builtins)
                .into_iter()
                .flat_map(|l| l.missing)
                .collect();
        for field in missing {
            let fixes = KNOWN
                .iter()
                .find(|(n, _)| *n == field)
                .map(|(n, v)| {
                    // `set` replaces the whole map: the fix is the
                    // document's fields with this one added.
                    let mut all = doc.fields.clone();
                    all.insert((*n).to_owned(), (*v).to_owned());
                    vec![json!([{"op": "set", "fields": {"fields": all}}])]
                })
                .unwrap_or_default();
            out.push(Raw {
                code: "dwg_field_missing",
                sheet,
                message: format!("note {k} asks for {{{field}}}, which the document doesn't fill"),
                details: vec![
                    ("field", json!(field)),
                    ("annotation", json!(k.to_string())),
                ],
                fixes,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::document::build::tests::{doc, inputs};

    const NOTED: &str = r#"{"kind":"ryueda.board-document","format":1,"name":"Fab","type":"custom",
      "fields":{"finish":"ENIG"},
      "sheets":{"s1":{"size":"ansi_b"}},
      "annotations":{"n1":{"type":"note","sheet":"s1","at":[30000000,250000000],"text":"FINISH {finish}, CLASS {class}"}}}"#;

    /// A field's fix, applied, fills it and keeps the document's other
    /// fields: linted again, nothing new is found and `finish` stays.
    #[test]
    fn a_fields_fix_applied_keeps_the_other_fields_and_finds_nothing_new() {
        let d = doc(NOTED);
        let i = inputs();
        let b = crate::board::document::build::build(&d, &i);
        let l = run("fab", &d, &i, &b, &Default::default());
        let codes = |l: &Linted| -> Vec<(Code, String)> {
            l.findings
                .iter()
                .map(|f| (f.error.code, f.error.details["field"].to_string()))
                .collect()
        };
        let before = codes(&l);
        let f = l
            .findings
            .iter()
            .find(|f| f.error.code == Code::DwgFieldMissing)
            .unwrap();
        let ops: Vec<serde_json::Value> = f.error.details["fixes"][0].as_array().unwrap().clone();
        let fixed = crate::board::document::cmd::edited(&d, &ops, crate::units::Unit::Mm).unwrap();
        assert_eq!(fixed.fields["finish"], "ENIG", "the other field is kept");
        assert_eq!(fixed.fields["class"], "2");
        let b = crate::board::document::build::build(&fixed, &i);
        let after = codes(&run("fab", &fixed, &i, &b, &Default::default()));
        assert!(
            after.iter().all(|c| before.contains(c)),
            "{after:?} against {before:?}"
        );
        assert!(
            after.iter().all(|(c, _)| *c != Code::DwgFieldMissing),
            "{after:?}"
        );
    }

    #[test]
    fn a_finding_has_its_points_and_fixes_and_takes_them_from_its_sheets_score() {
        let d = doc(NOTED);
        let i = inputs();
        let b = crate::board::document::build::build(&d, &i);
        let l = run("fab", &d, &i, &b, &Default::default());
        let f: Vec<&Fault> = l
            .findings
            .iter()
            .filter(|f| f.error.code == Code::DwgFieldMissing)
            .collect();
        assert_eq!(f.len(), 1, "{:?}", l.findings);
        let det = &f[0].error.details;
        assert_eq!(det["field"], "class");
        assert_eq!(det["annotation"], "n1");
        assert_eq!(det["sheet"], "s1");
        assert_eq!(det["lint"], true);
        assert_eq!(det["points"], rule("dwg_field_missing").unwrap().weight);
        assert_eq!(
            det["fixes"],
            json!([[{"op": "set", "fields": {"fields": {"class": "2", "finish": "ENIG"}}}]])
        );
        assert_eq!(f[0].severity, Severity::Warning);
        let lost: i64 = l
            .findings
            .iter()
            .filter(|f| f.error.details["sheet"] == "s1")
            .map(|f| f.error.details["points"].as_i64().unwrap())
            .sum();
        assert_eq!(l.scores["s1"], (100 - lost).max(0));
        // Off drops it; error raises it, with its weight.
        let mut prefs = Prefs::default();
        prefs
            .severity
            .insert("dwg_field_missing".into(), ryusch::lint::Severity::Off);
        assert!(
            run("fab", &d, &i, &b, &prefs)
                .findings
                .iter()
                .all(|f| f.error.code != Code::DwgFieldMissing)
        );
        prefs
            .severity
            .insert("dwg_field_missing".into(), ryusch::lint::Severity::Error);
        prefs.weights.insert("dwg_field_missing".into(), 7);
        let l = run("fab", &d, &i, &b, &prefs);
        let f = l
            .findings
            .iter()
            .find(|f| f.error.code == Code::DwgFieldMissing)
            .unwrap();
        assert_eq!(f.severity, Severity::Error);
        assert_eq!(f.error.details["points"], 7);
        assert_eq!(l.scores["s1"], 93);
    }
}
