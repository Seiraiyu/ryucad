//! `ryueda board lint` (ryueda 16.H): the board's lint findings and its
//! score, narrowed to a region or codes, and a rule explained.

use super::{Layer, Linted, Lints, Param, Prefs, Regions, ScopedPref, rule, unknown_rule};
use crate::board::drc::BoardCheck;
use crate::board::load::BoardFiles;
use crate::error::{Code, Error, Result};
use crate::id::Id;
use crate::session::Session;
use crate::write::{Writes, commit};
use ryusch::lint::Severity;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// `board.lint`: the board's lint (in `region`, of `codes`), or one rule
/// explained.
pub fn lint(
    session: &mut Session,
    board: &str,
    region: Option<&str>,
    codes: &[String],
    explain: Option<&str>,
    reference: Option<&str>,
    brief: bool,
) -> Result<Value> {
    let id = crate::board::cmd::find(session.project(), board)?
        .id
        .clone();
    if let Some(code) = explain {
        let c = match reference {
            Some(_) => Some(session.board_check(&id)?),
            None => None,
        };
        let b = &session.project().boards[&id];
        let lints = super::prefs(session.project(), b);
        return self::explain(b, &lints, code, c.as_deref().zip(reference));
    }
    if reference.is_some() {
        return Err(invalid("a ref goes with explain".into(), "ref".into()));
    }
    let c = session.board_check(&id)?;
    let b = &session.project().boards[&id];
    answer(
        b,
        &c,
        &super::prefs(session.project(), b),
        region,
        codes,
        brief,
    )
}

/// The board's lint answer from its check `c` under `prefs`.
pub fn answer(
    b: &BoardFiles,
    c: &BoardCheck,
    prefs: &Lints,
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

/// One setting's value for `r` (the whole board without it), and every
/// value offered for it, the winner marked.
fn offered<T: Copy>(
    o: &super::scoped::Offers<T>,
    s: Option<&crate::query::Subject>,
    shown: impl Fn(T) -> Value,
) -> (Value, String, Vec<Value>) {
    let won = s.map_or(o.whole(), |s| o.of(s));
    let all = (o.0.iter())
        .map(|x| {
            let mut v = json!({"value": shown(x.value), "source": x.source.word()});
            if let Some(q) = x.scope {
                v["scope"] = json!(q);
                if let Some(s) = s {
                    v["holds"] = json!(q.matches(s));
                }
            }
            if x.source == won.source {
                v["won"] = json!(true);
            }
            v
        })
        .collect();
    (shown(won.value), won.source.word(), all)
}

/// `--explain CODE`: the rule's words, weight and unit, and each
/// parameter's default and the board's value with its source; with
/// `reference`, the values that hold for that object, and every value
/// offered for it (ryueda 16.I).
pub fn explain(
    b: &BoardFiles,
    lints: &Lints,
    code: &str,
    at: Option<(&BoardCheck, &str)>,
) -> Result<Value> {
    let Some(r) = rule(code) else {
        return Err(unknown_rule(code, "explain"));
    };
    let of = at.map(|(c, _)| super::scoped::Subjects::new(&c.rules, &c.shapes, b.id.as_str()));
    let full = at.map(|(_, x)| {
        if x.starts_with(&format!("{}:", b.id)) {
            x.to_owned()
        } else {
            format!("{}:{x}", b.id)
        }
    });
    let subject = match (&of, &full, at) {
        (Some(of), Some(full), Some((_, said))) => {
            let words: Vec<&str> = r.of.iter().map(|x| x.word()).collect();
            if words.is_empty() {
                return Err(invalid(
                    format!("{code} is about the whole board: explain it without --ref"),
                    "ref".into(),
                ));
            }
            Some(of.named(full, r).ok_or_else(|| {
                Error::new(
                    Code::NotFound,
                    format!(
                        "board {} has no {} {said}: {code} is judged by {}",
                        b.id,
                        words.join(" or "),
                        words.join(" or ")
                    ),
                )
                .with("param", "ref")
                .with("ref", said)
            })?)
        }
        _ => None,
    };
    let s = subject.as_ref();
    let (weight, wsrc, weights) = offered(&lints.weight(code), s, |w| json!(w));
    let (severity, ssrc, severities) = offered(&lints.severity(code), s, |x| json!(x.word()));
    let params: Vec<Value> = r
        .params
        .iter()
        .map(|p| {
            let (value, source, all) = offered(&lints.param(code, p.name), s, |v| json!(v));
            let mut v = json!({"name": p.name, "default": p.default, "unit": p.unit,
                   "min": p.min, "max": p.max, "what": p.what,
                   "value": value, "source": source});
            if s.is_some() || all.len() > 1 {
                v["offered"] = json!(all);
            }
            v
        })
        .collect();
    let mut v = json!({
        "board": format!("board/{}", b.id),
        "revision": b.revision,
        "rule": r.rule,
        "weight_now": weight,
        "weight_source": wsrc,
        "severity_now": severity,
        "severity_source": ssrc,
        "params": params,
    });
    if s.is_some() || weights.len() > 1 {
        v["weights_offered"] = json!(weights);
    }
    if s.is_some() || severities.len() > 1 {
        v["severities_offered"] = json!(severities);
    }
    if let Some(l) = lints.mandatory(code) {
        v["mandatory"] = json!(l.word());
    }
    if let Some(full) = full {
        v["ref"] = json!(full);
    }
    if !r.of.is_empty() {
        v["judged_by"] = json!(r.of);
    }
    Ok(v)
}

/// What `board lint configure` changes: `null` puts a default back.
#[derive(Default)]
pub struct Change<'a> {
    pub weights: Option<&'a Map<String, Value>>,
    pub severity: Option<&'a Map<String, Value>>,
    /// By `CODE.NAME`.
    pub params: Option<&'a Map<String, Value>>,
    pub normalise_per: Option<&'a Value>,
    /// By rule, whether its findings are DRC errors too (ryueda 16.I).
    pub mandatory: Option<&'a Map<String, Value>>,
    /// The scoped preference the settings are of, made when it is new.
    pub scoped: Option<Scoped<'a>>,
    /// Scoped preferences taken out.
    pub remove: &'a [String],
}

/// Which scoped preference `configure` sets.
pub struct Scoped<'a> {
    pub id: &'a str,
    pub scope: Option<&'a crate::query::Query>,
    pub priority: Option<i64>,
    pub label: Option<&'a str>,
}

/// A change's settings as read: each rule's, with `None` for the default.
#[derive(Default)]
struct Settings {
    weights: Vec<(String, Option<i64>)>,
    severity: Vec<(String, Option<Severity>)>,
    params: Vec<(String, &'static str, Option<i64>)>,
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
        .with("wanted", json!({"min": p.min, "max": p.max})));
    }
    Ok(n)
}

/// `change`'s settings read, each against its rule.
fn settings(change: &Change) -> Result<Settings> {
    let mut out = Settings::default();
    for (code, v) in change.weights.into_iter().flatten() {
        if rule(code).is_none() {
            return Err(unknown_rule(code, &format!("weights/{code}")));
        }
        let w = if v.is_null() {
            None
        } else {
            let w = v.as_i64().filter(|w| (0..=1000).contains(w));
            Some(w.ok_or_else(|| {
                invalid(
                    format!("{code}'s weight is a whole number, 0 to 1000, not {v}"),
                    format!("weights/{code}"),
                )
            })?)
        };
        out.weights.push((code.clone(), w));
    }
    for (code, v) in change.severity.into_iter().flatten() {
        if rule(code).is_none() {
            return Err(unknown_rule(code, &format!("severity/{code}")));
        }
        let s = serde_json::from_value(v.clone()).map_err(|_| {
            invalid(
                format!("{code}'s severity is error, warning or off, not {v}"),
                format!("severity/{code}"),
            )
        })?;
        out.severity.push((code.clone(), s));
    }
    for (key, v) in change.params.into_iter().flatten() {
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
            .with("known", r.params.iter().map(|p| p.name).collect::<Vec<_>>()));
        };
        let n = if v.is_null() {
            None
        } else {
            Some(value(p, key, v)?)
        };
        out.params.push((code.to_owned(), p.name, n));
    }
    Ok(out)
}

fn set<V>(m: &mut BTreeMap<String, V>, k: &str, v: Option<V>) {
    match v {
        Some(v) => _ = m.insert(k.to_owned(), v),
        None => _ = m.remove(k),
    }
}

/// `prefs` with `change` made.
fn changed(mut prefs: Prefs, change: &Change) -> Result<Prefs> {
    let s = settings(change)?;
    for r in change.remove {
        if prefs.scoped.remove(r.as_str()).is_none() {
            return Err(Error::new(
                Code::NotFound,
                format!(
                    "there is no scoped preference {r}; there are {}",
                    ids(&prefs)
                ),
            )
            .with("param", "remove"));
        }
    }
    if let Some(at) = &change.scoped {
        scoped(&mut prefs, at, s)?;
    } else {
        for (code, w) in s.weights {
            set(&mut prefs.weights, &code, w);
        }
        for (code, x) in s.severity {
            set(&mut prefs.severity, &code, x);
        }
        for (code, name, n) in s.params {
            set(prefs.params.entry(code).or_default(), name, n);
        }
        prefs.params.retain(|_, m| !m.is_empty());
    }
    for (code, v) in change.mandatory.into_iter().flatten() {
        let at = format!("mandatory/{code}");
        if rule(code).is_none() {
            return Err(unknown_rule(code, &at));
        }
        match v {
            Value::Bool(true) => _ = prefs.mandatory.insert(code.clone()),
            Value::Bool(false) | Value::Null => _ = prefs.mandatory.remove(code),
            v => {
                return Err(invalid(
                    format!("{code} is mandatory or not: true or false, not {v}"),
                    at,
                ));
            }
        }
    }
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

fn ids(p: &Prefs) -> String {
    if p.scoped.is_empty() {
        return "none".into();
    }
    let ids: Vec<&str> = p.scoped.keys().map(|k| k.as_str()).collect();
    ids.join(", ")
}

/// The scoped preference `at` names given `s`: made when it is new, with a
/// scope and one rule's settings.
fn scoped(prefs: &mut Prefs, at: &Scoped, s: Settings) -> Result<()> {
    let id = Id::parse(at.id, "id")?;
    let mut codes: Vec<&str> = (s.weights.iter().map(|x| x.0.as_str()))
        .chain(s.severity.iter().map(|x| x.0.as_str()))
        .chain(s.params.iter().map(|x| x.0.as_str()))
        .collect();
    codes.sort_unstable();
    codes.dedup();
    let held = prefs.scoped.get(&id);
    let code = match (&codes[..], held) {
        ([c], None) => (*c).to_owned(),
        ([c], Some(h)) if h.rule == *c => h.rule.clone(),
        ([], Some(h)) => h.rule.clone(),
        ([], None) => {
            return Err(invalid(
                format!("{id} is new: give the weight, severity or params of the rule it is about"),
                "id".into(),
            ));
        }
        ([c], Some(h)) => {
            return Err(invalid(
                format!("{id} is about {}, not {c}: give {c}'s another ID", h.rule),
                "id".into(),
            ));
        }
        _ => {
            return Err(invalid(
                format!(
                    "a scoped preference is about one rule, not {}: give each its own ID",
                    codes.join(" and ")
                ),
                "id".into(),
            ));
        }
    };
    let next = prefs.scoped.values().map(|p| p.priority).max().unwrap_or(0) + 1;
    let mut p = match (held, at.scope) {
        (Some(h), q) => {
            let mut h = h.clone();
            if let Some(q) = q {
                h.scope = q.clone();
            }
            h
        }
        (None, Some(q)) => ScopedPref {
            priority: next,
            rule: code,
            scope: q.clone(),
            weight: None,
            severity: None,
            params: BTreeMap::new(),
            label: None,
        },
        (None, None) => {
            return Err(invalid(
                format!("{id} is new: say where it holds with a scope"),
                "scope".into(),
            ));
        }
    };
    if let Some(n) = at.priority {
        p.priority = n;
    }
    if let Some(l) = at.label {
        p.label = (!l.is_empty()).then(|| l.to_owned());
    }
    for (_, w) in s.weights {
        p.weight = w;
    }
    for (_, x) in s.severity {
        p.severity = x;
    }
    for (_, name, n) in s.params {
        set(&mut p.params, name, n);
    }
    if p.weight.is_none() && p.severity.is_none() && p.params.is_empty() {
        return Err(invalid(
            format!("{id} would set nothing: remove it instead"),
            "id".into(),
        ));
    }
    prefs.scoped.insert(id, p);
    Ok(())
}

/// Refuses `new` where the change makes what its file can't hold, or a
/// setting a stronger layer holds: the first new fault, by its pointer.
fn judge(new: &Prefs, old: &Prefs, lints: impl Fn(&Prefs) -> Lints, layer: Layer) -> Result<()> {
    let had: BTreeSet<String> = old
        .check_in(layer, "", "")
        .iter()
        .map(|f| f.error.message.clone())
        .collect();
    if let Some(f) = (new.check_in(layer, "", "").into_iter())
        .find(|f| f.is_error() && !had.contains(&f.error.message))
    {
        let mut e = invalid(
            f.error.message.clone(),
            f.error.details["pointer"]
                .as_str()
                .unwrap_or_default()
                .trim_start_matches('/')
                .to_owned(),
        );
        if let Some(t) = f.error.details.get("terms") {
            e = e.with("terms", t.clone());
        }
        return Err(e);
    }
    let (was, is) = (json!(old), json!(new));
    for f in lints(new).locked(layer, "", "") {
        let at = f.error.details["pointer"].as_str().unwrap_or_default();
        if was.pointer(at) != is.pointer(at) {
            return Err(Error::new(Code::StyleLocked, f.error.message.clone())
                .with("lock", f.error.details["lock"].clone())
                .with("param", at.trim_start_matches('/')));
        }
    }
    Ok(())
}

/// A board's lint now, whole.
fn whole(session: &mut Session, id: &Id) -> Result<Linted> {
    let c = session.board_check(id)?;
    let p = session.project();
    let lints = super::prefs(p, &p.boards[id]);
    Ok(super::lint(&c, &lints, &Regions::of(&c)))
}

/// `board.lint.configure`: the board's `lint.json` changed (deleted when
/// it is left holding nothing), and what that did to its lint.
pub fn configure(
    session: &mut Session,
    board: &str,
    layer: Layer,
    change: Change,
    expected: Option<&str>,
) -> Result<Value> {
    if layer != Layer::Board {
        if !board.is_empty() {
            return Err(invalid(
                format!(
                    "the {}'s preferences are every board's: name no board",
                    if layer == Layer::Org {
                        "organisation"
                    } else {
                        "project"
                    }
                ),
                "board".into(),
            ));
        }
        return layered(session, layer, &change, expected);
    }
    let b = crate::board::cmd::find(session.project(), board)?;
    crate::server::check_revision(&format!("board {}", b.id), &b.revision, expected)?;
    // A file that doesn't read is never written over.
    let was = match &b.lint {
        Some(l) => l.item.as_ref().map_err(Clone::clone)?.clone(),
        None => Prefs::default(),
    };
    let id = b.id.clone();
    let prefs = changed(was.clone(), &change)?;
    judge(
        &prefs,
        &was,
        |own| Lints::under(session.project(), own.clone()),
        layer,
    )?;
    let before = whole(session, &id)?;
    let path = format!("{}/{}", crate::board::file::board_dir(&id), super::FILE);
    let mut w = Writes::default();
    if prefs.is_empty() {
        w.delete(path.clone());
    } else {
        w.put(path.clone(), &prefs, super::KIND);
    }
    commit(session, &format!("board {id} lint preferences"), w)?;
    let after = whole(session, &id)?;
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

/// [`configure`] of the project's `lint.json` or the organisation's style
/// (ryueda 16.I), and what that did to each board's lint.
fn layered(
    session: &mut Session,
    layer: Layer,
    change: &Change,
    expected: Option<&str>,
) -> Result<Value> {
    use crate::project::{LINT, ProjectKind};
    let p = session.project();
    crate::server::check_revision("the project", &p.revision, expected)?;
    let library = p.manifest.project_kind == ProjectKind::Library;
    if layer == Layer::Project && library {
        return Err(invalid(
            "a library doesn't tune the built-in board rules; in an organisation's library, --org sets its style's".into(),
            "layer".into(),
        ));
    }
    // The organisation's style: this library's own, or the one the project
    // names, as `lint rule --org` writes that library's rules.
    let (path, style) = match layer {
        Layer::Org if library => (
            crate::project::STYLE.to_owned(),
            Some(p.style.item.clone()?),
        ),
        Layer::Org => {
            let (Some(alias), Some(o)) = (&p.manifest.schematic.style_from, &p.org_style) else {
                return Err(invalid(
                    "the project has no organisation: schematic.style_from names its library"
                        .into(),
                    "layer".into(),
                ));
            };
            // One in another repository is refused here, as its rules are.
            p.library(alias.as_str())?;
            (o.path.clone(), Some(o.style.item.clone()?))
        }
        _ => (LINT.to_owned(), None),
    };
    let own = p.lint.item.clone()?;
    let was = match &style {
        Some(s) => s.lint.board.clone(),
        None => p.lint_board.clone(),
    };
    let prefs = changed(was.clone(), change)?;
    let lints = |x: &Prefs| {
        if layer == Layer::Org {
            Lints::new(Prefs::EMPTY, Prefs::EMPTY, x.clone(), BTreeSet::new())
        } else {
            Lints::over(session.project(), x.clone())
        }
    };
    judge(&prefs, &was, lints, layer)?;
    let boards: Vec<Id> = session.project().boards.keys().cloned().collect();
    // A board that can't be checked has no score: its own faults say why.
    let before: Vec<Option<Linted>> = boards.iter().map(|b| whole(session, b).ok()).collect();
    let text = match style {
        None => crate::lint::text(&own, &prefs),
        Some(mut s) => {
            s.lint.board = prefs.clone();
            (s != crate::style::Style::default())
                .then(|| crate::doc::to_string(&s, crate::style::KIND, crate::style::format_of(&s)))
        }
    };
    let mut w = Writes::default();
    w.0.push((path.clone(), text));
    let what = if layer == Layer::Org {
        "the organisation's board lint preferences"
    } else {
        "the project's board lint preferences"
    };
    commit(session, what, w)?;
    let mut said = Vec::new();
    for (id, before) in boards.iter().zip(before) {
        let after = whole(session, id).ok();
        let mut v = json!({
            "board": format!("board/{id}"),
            "score": {"before": before.as_ref().map(|l| l.score.value),
                      "after": after.as_ref().map(|l| l.score.value)},
        });
        if let (Some(before), Some(after)) = (&before, &after) {
            v["lint"] = super::delta(before, after, true);
            v["notes"] = json!(after.notes);
        }
        said.push(v);
    }
    Ok(json!({
        "layer": layer.word_of(),
        "path": path,
        "revision": session.project().revision,
        "file": (!prefs.is_empty()).then_some(&prefs),
        "boards": said,
    }))
}
