//! `ryueda board lint` (ryueda 16.H): the board's lint findings and its
//! score, narrowed to a region or codes, and a rule explained.

use super::{Linted, Prefs, Regions, rule, unknown_rule};
use crate::board::drc::BoardCheck;
use crate::board::load::BoardFiles;
use crate::error::{Code, Error, Result};
use crate::session::Session;
use serde_json::{Value, json};

/// `board.lint`: the board's lint (in `region`, of `codes`), or one rule
/// explained.
pub fn lint(
    session: &mut Session,
    board: &str,
    region: Option<&str>,
    codes: &[String],
    explain: Option<&str>,
    brief: bool,
) -> Result<Value> {
    let id = crate::board::cmd::find(session.project(), board)?
        .id
        .clone();
    if let Some(code) = explain {
        let b = &session.project().boards[&id];
        return self::explain(b, &super::prefs(b), code);
    }
    let c = session.board_check(&id)?;
    let b = &session.project().boards[&id];
    answer(b, &c, &super::prefs(b), region, codes, brief)
}

/// The board's lint answer from its check `c` under `prefs`.
pub fn answer(
    b: &BoardFiles,
    c: &BoardCheck,
    prefs: &Prefs,
    region: Option<&str>,
    codes: &[String],
    brief: bool,
) -> Result<Value> {
    for code in codes {
        if rule(code).is_none() {
            return Err(unknown_rule(code).with("param", "code").with(
                "codes",
                super::RULES.iter().map(|r| r.code()).collect::<Vec<_>>(),
            ));
        }
    }
    let regions = Regions::of(c);
    let mut linted = super::lint(c, prefs, &regions);
    if let Some(r) = region {
        let Some(found) = regions
            .get(r)
            .or_else(|| regions.get(&format!("block:{r}")))
        else {
            return Err(Error::new(
                Code::NotFound,
                format!(
                    "board {} has no region {r}: rooms and blocks are {}",
                    b.id,
                    if regions.regions.is_empty() {
                        "none".to_owned()
                    } else {
                        regions
                            .regions
                            .iter()
                            .map(|x| x.id.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    }
                ),
            )
            .with("param", "region")
            .with(
                "regions",
                regions
                    .regions
                    .iter()
                    .map(|x| x.id.clone())
                    .collect::<Vec<_>>(),
            ));
        };
        linted = linted.in_region(found, c, &regions);
    }
    if !codes.is_empty() {
        linted
            .findings
            .retain(|f| codes.iter().any(|k| *k == super::name(f.code)));
    }
    Ok(to_json(b, &linted, brief))
}

/// The answer's JSON: the board, its revision, the score, the findings
/// (counts by code and the first five when `brief`) and the notes.
pub fn to_json(b: &BoardFiles, l: &Linted, brief: bool) -> Value {
    let (errors, warnings) = l.counts();
    let mut by_code = std::collections::BTreeMap::<String, u64>::new();
    for f in &l.findings {
        *by_code.entry(super::name(f.code)).or_default() += 1;
    }
    let findings = if brief {
        json!(
            l.findings
                .iter()
                .take(5)
                .map(|f| json!({"id": f.id, "code": f.code, "refs": f.refs,
                                "message": f.message, "points": f.details["points"]}))
                .collect::<Vec<_>>()
        )
    } else {
        json!(l.findings)
    };
    let mut v = json!({
        "board": format!("board/{}", b.id),
        "revision": b.revision,
        "score": l.score_json(),
        "findings": findings,
        "by_code": by_code,
        "errors": errors,
        "warnings": warnings,
        "notes": l.notes,
    });
    if brief {
        v["findings_count"] = json!(l.findings.len());
    }
    v
}

/// `--explain CODE`: the rule's words, weight and unit, and each
/// parameter's default and the board's value with its source.
pub fn explain(b: &BoardFiles, prefs: &Prefs, code: &str) -> Result<Value> {
    let Some(r) = rule(code) else {
        return Err(unknown_rule(code).with("param", "explain").with(
            "codes",
            super::RULES.iter().map(|r| r.code()).collect::<Vec<_>>(),
        ));
    };
    let (weight, wsrc) = prefs.weight(code);
    let (severity, ssrc) = prefs.severity(code);
    let params: Vec<Value> = r
        .params
        .iter()
        .map(|p| {
            let (value, source) = prefs.param(code, p.name);
            json!({"name": p.name, "default": p.default, "unit": p.unit,
                   "min": p.min, "max": p.max, "what": p.what,
                   "value": value, "source": source.word()})
        })
        .collect();
    Ok(json!({
        "board": format!("board/{}", b.id),
        "revision": b.revision,
        "rule": r.rule,
        "weight_now": weight,
        "weight_source": wsrc.word(),
        "severity_now": severity.word(),
        "severity_source": ssrc.word(),
        "params": params,
    }))
}
