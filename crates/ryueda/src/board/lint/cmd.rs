//! `ryueda board lint` (ryueda 16.H): the board's lint findings and its
//! score, narrowed to a region or codes, and a rule explained.

use super::{Linted, Param, Prefs, Regions, rule, unknown_rule};
use crate::board::drc::BoardCheck;
use crate::board::load::BoardFiles;
use crate::error::{Code, Error, Result};
use crate::session::Session;
use crate::write::{Writes, commit};
use serde_json::{Map, Value, json};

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
            return Err(unknown_rule(code, "code"));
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
                .map(super::short)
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
        return Err(unknown_rule(code, "explain"));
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

/// What `board lint configure` changes: `null` puts a default back.
pub struct Change<'a> {
    pub weights: &'a Map<String, Value>,
    pub severity: &'a Map<String, Value>,
    /// By `CODE.NAME`.
    pub params: &'a Map<String, Value>,
    pub normalise_per: Option<&'a Value>,
}

fn invalid(message: String, param: String) -> Error {
    Error::new(Code::InvalidParam, message).with("param", param)
}

/// A parameter's value as people write it: a length or an angle with its
/// unit (a bare number is nanometres or millidegrees, as the file holds
/// it), or a whole number.
fn value(p: &Param, key: &str, v: &Value) -> Result<i64> {
    let bad = || {
        let like = match p.unit {
            "nm" => "a length (5mm)",
            "mdeg" => "an angle (45deg)",
            "flag" => "0 or 1",
            _ => "a whole number",
        };
        invalid(
            format!("{key} is {like}, not {v}: {}", p.what),
            format!("params/{key}"),
        )
    };
    let n = match (v.as_i64(), v.as_str(), p.unit) {
        (Some(n), ..) => n,
        (_, Some(t), "nm") => {
            crate::coord::nm(&json!(t), crate::units::Unit::Mm).map_err(|_| bad())?
        }
        (_, Some(t), "mdeg") => t
            .strip_suffix("deg")
            .and_then(|t| t.trim().parse::<f64>().ok())
            .filter(|d| d.is_finite())
            .map(|d| (d * 1000.0).round() as i64)
            .ok_or_else(bad)?,
        _ => return Err(bad()),
    };
    if n < p.min || n > p.max {
        return Err(invalid(
            format!(
                "{key} = {n} is out of its range {}..={} {}",
                p.min, p.max, p.unit
            ),
            format!("params/{key}"),
        )
        .with("min", p.min)
        .with("max", p.max));
    }
    Ok(n)
}

/// `prefs` with `change` made.
fn changed(mut prefs: Prefs, change: &Change) -> Result<Prefs> {
    for (code, v) in change.weights {
        if rule(code).is_none() {
            return Err(unknown_rule(code, &format!("weights/{code}")));
        }
        if v.is_null() {
            prefs.weights.remove(code);
            continue;
        }
        let w = v
            .as_i64()
            .filter(|w| (0..=1000).contains(w))
            .ok_or_else(|| {
                invalid(
                    format!("{code}'s weight is a whole number, 0 to 1000, not {v}"),
                    format!("weights/{code}"),
                )
            })?;
        prefs.weights.insert(code.clone(), w);
    }
    for (code, v) in change.severity {
        if rule(code).is_none() {
            return Err(unknown_rule(code, &format!("severity/{code}")));
        }
        if v.is_null() {
            prefs.severity.remove(code);
            continue;
        }
        let s = serde_json::from_value(v.clone()).map_err(|_| {
            invalid(
                format!("{code}'s severity is error, warning or off, not {v}"),
                format!("severity/{code}"),
            )
        })?;
        prefs.severity.insert(code.clone(), s);
    }
    for (key, v) in change.params {
        let (code, name) = key.split_once('.').ok_or_else(|| {
            invalid(
                format!("{key} isn't a rule's parameter: CODE.NAME"),
                format!("params/{key}"),
            )
        })?;
        let Some(r) = rule(code) else {
            return Err(unknown_rule(code, &format!("params/{key}")));
        };
        // `loop_max` is `loop_max_nm`: the value says its unit.
        let named = |p: &&Param| {
            p.name == name
                || p.name
                    .strip_suffix(p.unit)
                    .and_then(|n| n.strip_suffix('_'))
                    == Some(name)
        };
        let Some(p) = r.params.iter().find(named) else {
            return Err(invalid(
                format!("{code} has no parameter {name}; it has {}", super::names(r)),
                format!("params/{key}"),
            )
            .with(
                "params",
                r.params.iter().map(|p| p.name).collect::<Vec<_>>(),
            ));
        };
        let of = prefs.params.entry(code.to_owned()).or_default();
        if v.is_null() {
            of.remove(p.name);
        } else {
            of.insert(p.name.to_owned(), value(p, key, v)?);
        }
    }
    prefs.params.retain(|_, m| !m.is_empty());
    match change.normalise_per {
        None => {}
        Some(Value::Null) => prefs.normalise_per = None,
        Some(v) => {
            let n = v
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .filter(|n| *n > 0)
                .ok_or_else(|| {
                    invalid(
                        format!("normalise_per is a whole number, 1 or more, not {v}"),
                        "normalise_per".into(),
                    )
                })?;
            prefs.normalise_per = Some(n);
        }
    }
    Ok(prefs)
}

/// `board.lint.configure`: the board's `lint.json` changed (deleted when
/// it is left holding nothing), and what that did to its lint.
pub fn configure(
    session: &mut Session,
    board: &str,
    change: Change,
    expected: Option<&str>,
) -> Result<Value> {
    let b = crate::board::cmd::find(session.project(), board)?;
    crate::server::check_revision(&format!("board {}", b.id), &b.revision, expected)?;
    // A file that doesn't read is never written over.
    if let Some(l) = &b.lint {
        l.item.as_ref().map_err(Clone::clone)?;
    }
    let (id, was) = (b.id.clone(), super::prefs(b));
    let prefs = changed(was.clone(), &change)?;
    let full = |c: &BoardCheck, prefs: &Prefs| super::lint(c, prefs, &Regions::of(c));
    let before = full(&*session.board_check(&id)?, &was);
    let path = format!("{}/{}", crate::board::file::board_dir(&id), super::FILE);
    let mut w = Writes::default();
    if prefs.is_empty() {
        w.delete(path.clone());
    } else {
        w.put(path.clone(), &prefs, super::KIND);
    }
    commit(session, &format!("board {id} lint preferences"), w)?;
    let after = full(&*session.board_check(&id)?, &prefs);
    let b = &session.project().boards[&id];
    Ok(json!({
        "board": format!("board/{id}"),
        "revision": b.revision,
        "path": path,
        "file": (!prefs.is_empty()).then_some(&prefs),
        "score": {"before": before.score.value, "after": after.score.value},
        "lint": super::delta(&before, &after, false),
        "notes": after.notes,
    }))
}
