//! `lint rule`: user rules written, shown and listed in their layers
//! (ryueda 18.D). A project rule is `rules/<id>.json`; an organisation's
//! or a library's is that library project's `library/rules/<id>.json`,
//! written from here as an import `--into` writes; a person's is the
//! `lint.rules.<id>` preference, written on this machine and never
//! through a session or its log.

use crate::error::{Code, Error, Result};
use crate::project::{Project, SELF};
use crate::rulelang::rule::{self, Rule};
use crate::rulelang::{Layer, layers};
use crate::session::Session;
use crate::source::join;
use serde_json::{Value, json};

/// Where a rule is written: a layer's folder (relative to the project)
/// and the revision that guards it.
struct Home {
    layer: Layer,
    dir: String,
    revision: String,
    what: String,
}

fn usage(m: impl Into<String>) -> Error {
    Error::new(Code::Usage, m)
}

/// The layer `name` names: `project`, `org` or `lib/<alias>`.
fn home(p: &Project, name: &str) -> Result<Home> {
    let lib_home = |layer: Layer, alias: &str| -> Result<Home> {
        let lib = p.library(alias)?;
        Ok(Home {
            what: format!("library {alias}"),
            dir: join(&join(&lib.base, crate::library::DIR), rule::DIR),
            revision: lib.revision.clone(),
            layer,
        })
    };
    match name {
        "project" => Ok(Home {
            layer: Layer::Project,
            dir: rule::DIR.to_owned(),
            revision: p.revision.clone(),
            what: "the project".into(),
        }),
        "org" => {
            let alias = p
                .manifest
                .schematic
                .style_from
                .as_ref()
                .map(|a| a.as_str().to_owned())
                .ok_or_else(|| {
                    usage("the project has no organisation: schematic.style_from names its library")
                })?;
            lib_home(Layer::Org, &alias)
        }
        other => match other.strip_prefix("lib/") {
            Some(SELF) => Err(usage(
                "this project's own rules are the project layer's: --project",
            )),
            Some(alias) => {
                let org = p.manifest.schematic.style_from.as_ref().map(|a| a.as_str());
                if org == Some(alias) {
                    return Err(usage(format!(
                        "{alias} is the organisation's library: its rules are the org layer's (--org)"
                    )));
                }
                lib_home(Layer::Library(alias.to_owned()), alias)
            }
            None => Err(usage(format!(
                "{other:?} isn't a layer: project, org, lib/<alias>, or (on this machine) me"
            ))),
        },
    }
}

/// `rule` read and judged as a rule of `id` (when given), or
/// `rule_invalid` at the first fault's pointer.
pub fn judged(v: &Value) -> Result<Rule> {
    let mut v = v.clone();
    if let Value::Object(o) = &mut v {
        o.remove("kind");
        o.remove("format");
    }
    let r: Rule = serde_json::from_value(v).map_err(|e| {
        Error::new(Code::RuleInvalid, format!("the rule doesn't read: {e}")).with("pointer", "")
    })?;
    if let Some(f) = rule::faults(&r, None).into_iter().next() {
        return Err(f.error);
    }
    Ok(r)
}

/// A rule's file text.
fn text(r: &Rule) -> String {
    crate::doc::to_string(r, rule::KIND, rule::format_of(r))
}

/// The answer to a write: the rule as it now stands.
/// The answer to a write: the rule as it now stands, and the blocks laid
/// out again in the same change because what the rules derive moved.
fn answer(
    session: &Session,
    full: &str,
    path: &str,
    r: Option<&Rule>,
    laid_out: &[String],
) -> Value {
    json!({
        "full": full,
        "path": path,
        "rule": r,
        "laid_out": laid_out,
        "revision": session.project().revision,
    })
}

/// `lint.rule.add`: rule `v` written into layer `layer`; its ID must be
/// new there.
pub fn add(
    session: &mut Session,
    layer: &str,
    v: &Value,
    expected: Option<&str>,
    dry_run: bool,
    from_comment: Option<&str>,
) -> Result<Value> {
    let p = session.project();
    let h = home(p, layer)?;
    crate::server::check_revision(&h.what, &h.revision, expected)?;
    let r = match from_comment {
        Some(f) => {
            let (start, board) = match f.strip_prefix("comment/") {
                Some(id) => of_comment(p, &h.layer, id)?,
                None => (self::from_comment(p, &h.layer, f)?, false),
            };
            if v.get("require").is_none() {
                return Err(unsaid(&start, board));
            }
            judged(&merged(start, v)?)?
        }
        None => judged(v)?,
    };
    let full = h.layer.full(&r.id);
    let path = join(&h.dir, &format!("{}.json", r.id));
    if layers::Layers::of(p, None).get(&full).is_some()
        || crate::source::Source::read(&*session.files(), &path)?.is_some()
    {
        return Err(Error::new(
            Code::DuplicateId,
            format!("{full} is a rule already: edit it"),
        )
        .with("rule", &full)
        .with("path", &path));
    }
    let mut w = crate::write::Writes::default();
    w.0.push((path.clone(), Some(text(&r))));
    if dry_run {
        return tried(session, &w, Some(&r));
    }
    let laid = crate::write::commit_laying(session, &format!("rule {full}"), w)?;
    Ok(answer(session, &full, &path, Some(&r), &laid))
}

/// A file rule in effect by its full ID, or `not_found` listing them.
fn found(p: &Project, full: &str) -> Result<crate::rulelang::Effective> {
    let l = layers::Layers::of(p, None);
    l.get(full).cloned().ok_or_else(|| {
        let known: Vec<&str> = l.rules.iter().map(|r| r.full.as_str()).collect();
        Error::new(
            Code::NotFound,
            format!(
                "{full} isn't a rule in effect: {}",
                if known.is_empty() {
                    "there are none".to_owned()
                } else {
                    known.join(", ")
                }
            ),
        )
        .with("rule", full)
        .with("rules", &known)
    })
}

/// The revision guarding a rule's layer.
fn guard(p: &Project, layer: &Layer) -> Result<(String, String)> {
    match layer {
        Layer::Project => home(p, "project"),
        Layer::Org => home(p, "org"),
        Layer::Library(a) => home(p, &format!("lib/{a}")),
        Layer::Person => Err(usage("a person's rules are written on their machine")),
    }
    .map(|h| (h.what, h.revision))
}

/// `patch`'s keys over `v`'s: `null` takes a key off.
pub fn merged(mut v: Value, patch: &Value) -> Result<Value> {
    let Value::Object(patch) = patch else {
        return Err(usage("an edit is a JSON object of the rule's fields"));
    };
    let o = v.as_object_mut().expect("a rule is an object");
    for (k, x) in patch {
        if k == "id" && x.as_str() != o.get("id").and_then(Value::as_str) {
            return Err(usage(
                "a rule's ID names its file: remove it and add it again under the new one",
            ));
        }
        if x.is_null() {
            o.remove(k);
        } else {
            o.insert(k.clone(), x.clone());
        }
    }
    Ok(v)
}

/// `lint.rule.edit`: `patch`'s fields over rule `full`'s.
pub fn edit(
    session: &mut Session,
    full: &str,
    patch: &Value,
    expected: Option<&str>,
    dry_run: bool,
) -> Result<Value> {
    let p = session.project();
    let e = found(p, full)?;
    let (what, revision) = guard(p, &e.layer)?;
    crate::server::check_revision(&what, &revision, expected)?;
    let v = serde_json::to_value(&*e.rule).expect("rules serialize");
    let r = judged(&merged(v, patch)?)?;
    let mut w = crate::write::Writes::default();
    w.0.push((e.path.clone(), Some(text(&r))));
    if dry_run {
        return tried(session, &w, Some(&r));
    }
    let laid = crate::write::commit_laying(session, &format!("rule {full}"), w)?;
    Ok(answer(session, full, &e.path, Some(&r), &laid))
}

/// `lint.rule.remove`: rule `full`'s file deleted.
pub fn remove(session: &mut Session, full: &str, expected: Option<&str>) -> Result<Value> {
    let p = session.project();
    let e = found(p, full)?;
    let (what, revision) = guard(p, &e.layer)?;
    crate::server::check_revision(&what, &revision, expected)?;
    let mut w = crate::write::Writes::default();
    w.delete(e.path.clone());
    let laid = crate::write::commit_laying(session, &format!("rule {full}"), w)?;
    Ok(answer(session, full, &e.path, None, &laid))
}

/// `lint.rule.show`: one rule in effect, a person's too, with what the
/// layers make of it.
pub fn show(p: &Project, full: &str) -> Result<Value> {
    let l = crate::rulelang::cache::layers(p, layers::personal().as_ref());
    let e = l.get(full).ok_or_else(|| {
        let known: Vec<&str> = l.rules.iter().map(|r| r.full.as_str()).collect();
        Error::new(
            Code::NotFound,
            format!("{full} isn't a rule in effect: {}", known.join(", ")),
        )
        .with("rule", full)
        .with("rules", &known)
    })?;
    Ok(json!({
        "full": e.full,
        "layer": e.full.split_once(':').map_or("", |(l, _)| l),
        "path": e.path,
        "rule": &*e.rule,
        "effective": {
            "severity": e.severity.as_str(),
            "weight": e.weight,
            "locked": e.locked,
            "mandatory": e.mandatory(),
        },
    }))
}

/// The person's rules as the preference holds them.
fn personal_map() -> serde_json::Map<String, Value> {
    match layers::personal() {
        Some(Value::Object(m)) => m,
        _ => serde_json::Map::new(),
    }
}

fn personal_answer(id: &str, r: Option<&Rule>, set: Value) -> Value {
    json!({
        "full": Layer::Person.full(id),
        "path": format!("preferences:{}.{id}", layers::PREF),
        "rule": r,
        "preferences": set["path"],
    })
}

/// The preference's value for rule `r`: the rule without its ID (the
/// key holds it).
fn pref_value(r: &Rule) -> Value {
    let mut v = serde_json::to_value(r).expect("rules serialize");
    if let Value::Object(o) = &mut v {
        o.remove("id");
    }
    v
}

/// `lint rule add --personal`: rule `v` put into the person's
/// preferences (one already there under its ID is replaced).
pub fn personal_add(v: &Value) -> Result<Value> {
    let r = judged(v)?;
    let mut m = personal_map();
    m.insert(r.id.clone(), pref_value(&r));
    let set = crate::config::set(layers::PREF, Value::Object(m))?;
    Ok(personal_answer(&r.id, Some(&r), set))
}

/// The person's rule `id` (from `me:<id>`) as stored, its ID put back.
fn personal_rule(m: &serde_json::Map<String, Value>, full: &str) -> Result<(String, Value)> {
    let id = full
        .strip_prefix("me:")
        .ok_or_else(|| usage(format!("{full} isn't a person's rule (me:<id>)")))?;
    let mut v = m.get(id).cloned().ok_or_else(|| {
        Error::new(Code::NotFound, format!("{full} isn't one of your rules"))
            .with("rule", full)
            .with(
                "rules",
                m.keys().map(|k| format!("me:{k}")).collect::<Vec<_>>(),
            )
    })?;
    if let Value::Object(o) = &mut v {
        o.insert("id".into(), json!(id));
    }
    Ok((id.to_owned(), v))
}

/// `lint rule edit me:<id>`.
pub fn personal_edit(full: &str, patch: &Value) -> Result<Value> {
    let mut m = personal_map();
    let (id, v) = personal_rule(&m, full)?;
    let r = judged(&merged(v, patch)?)?;
    m.insert(id.clone(), pref_value(&r));
    let set = crate::config::set(layers::PREF, Value::Object(m))?;
    Ok(personal_answer(&id, Some(&r), set))
}

/// `lint rule remove me:<id>`.
pub fn personal_remove(full: &str) -> Result<Value> {
    let mut m = personal_map();
    let (id, _) = personal_rule(&m, full)?;
    m.remove(&id);
    let set = crate::config::set(layers::PREF, Value::Object(m))?;
    Ok(personal_answer(&id, None, set))
}

/// A user rule's state in `list`: `mandatory` and `locked` (the
/// organisation's say), `off`, `overridden` (`lint.json` sets its weight
/// or severity), else `on`.
pub(crate) fn state(p: &Project, e: &crate::rulelang::Effective) -> &'static str {
    let own = p.lint.item.as_ref().ok();
    let set =
        own.is_some_and(|l| l.weights.contains_key(&e.full) || l.severity.contains_key(&e.full));
    if e.mandatory() {
        "mandatory"
    } else if e.locked {
        "locked"
    } else if e.severity == rule::Severity::Off {
        "off"
    } else if set {
        "overridden"
    } else {
        "on"
    }
}

/// Every laid-out block's findings, built-in and user rules', counted by
/// code and by full ID: each block laid out and judged once, every rule
/// judged, an `off` one too.
fn counts(
    p: &Project,
    l: &layers::Layers,
) -> (
    std::collections::BTreeMap<String, u64>,
    std::collections::BTreeMap<String, u64>,
) {
    let mut all = l.clone();
    for e in &mut all.rules {
        if e.severity == rule::Severity::Off {
            e.severity = rule::Severity::Warning;
        }
    }
    let prefs = crate::lint::prefs(p);
    let mut builtin = std::collections::BTreeMap::new();
    let mut user = std::collections::BTreeMap::new();
    for b in p.conn.blocks.values() {
        let Some(Ok(_)) = &b.layout else { continue };
        let Ok(laid) = crate::schem::lay(p, b, None, &[], ryusch::input::Relayout::None) else {
            continue;
        };
        let (found, _) = crate::schem::lint(&laid, &prefs);
        for f in found {
            *builtin.entry(f.code.to_string()).or_insert(0) += 1;
        }
        let found = crate::rulelang::block_findings_with(p, b, &laid, &all);
        for f in found {
            if crate::correct::rule(&f.code).is_some() {
                *builtin.entry(f.code.clone()).or_insert(0) += 1;
                continue;
            }
            let full = f.details["rule"].as_str().unwrap_or_default().to_owned();
            *user.entry(full).or_insert(0) += 1;
        }
    }
    (builtin, user)
}

/// `lint.rule.list`: the rules by layer (built-in, the organisation's,
/// each library's, the project's, the person's), each with its settings
/// after the layers, its state and its findings over every laid-out
/// block, or every board for a board rule.
pub fn list(session: &mut Session) -> Result<Value> {
    let l = crate::rulelang::cache::layers(session.project(), layers::personal().as_ref());
    // A board rule's findings are its boards' (ryueda 16.I).
    let on_boards: Vec<&crate::rulelang::Effective> =
        l.rules.iter().filter(|e| e.board()).collect();
    let on_boards = crate::board::lint::cmd::counts(session, &on_boards)?;
    let p = session.project();
    let (by_code, mut by_rule) = counts(p, &l);
    by_rule.extend(on_boards);
    let prefs = crate::lint::prefs(p);
    let cascade = crate::cascade::Layers::of(p);
    let own = p.lint.item.as_ref().ok();
    let builtin: Vec<Value> = crate::lint::builtin()
        .map(|r| {
            let severity = crate::lint::severity_of(&prefs, r.code);
            let locked = cascade.locked(&format!("lint.severity.{}", r.code))
                || cascade.locked(&format!("lint.weights.{}", r.code));
            let set = own
                .is_some_and(|o| o.weights.contains_key(r.code) || o.severity.contains_key(r.code));
            let state = if locked {
                "locked"
            } else if severity == ryusch::lint::Severity::Off {
                "off"
            } else if set {
                "overridden"
            } else {
                "on"
            };
            json!({
                "full": r.code,
                "what": r.what,
                "severity": severity.word(),
                "weight": if crate::correct::rule(r.code).is_some() {
                    crate::correct::weight(&prefs, r.code)
                } else {
                    prefs.weights.get(r.code).copied().unwrap_or(r.weight)
                },
                "state": state,
                "findings": by_code.get(r.code).copied().unwrap_or(0),
            })
        })
        .collect();
    let mut layers_out = vec![json!({"layer": "builtin", "rules": builtin})];
    let mut names: Vec<String> = Vec::new();
    if p.manifest.schematic.style_from.is_some() {
        names.push("org".into());
    }
    let org = p.manifest.schematic.style_from.as_ref().map(|a| a.as_str());
    for (alias, lib) in p.libraries.iter() {
        if alias != SELF && Some(alias.as_str()) != org && lib.is_ok() {
            names.push(format!("lib/{alias}"));
        }
    }
    names.push("project".into());
    names.push("me".into());
    for name in names {
        let rules: Vec<Value> = l
            .rules
            .iter()
            .filter(|e| e.full.rsplit_once(':').is_some_and(|(x, _)| x == name))
            .map(|e| {
                json!({
                    "full": e.full,
                    "what": e.rule.what,
                    "why": e.rule.why,
                    "fix": e.rule.fix,
                    "of": if e.board() { "board" } else { "schematic" },
                    "severity": e.severity.as_str(),
                    "weight": e.weight,
                    "state": state(p, e),
                    "findings": by_rule.get(&e.full).copied().unwrap_or(0),
                    "path": e.path,
                })
            })
            .collect();
        layers_out.push(json!({"layer": name, "rules": rules}));
    }
    Ok(json!({
        "layers": layers_out,
        "faults": crate::fault::list(&l.faults),
        "revision": p.revision,
    }))
}

/// `lint --explain <full ID>`: a user rule, a person's too, with the
/// project's weight and severity for it and who decides them.
pub fn explain(p: &Project, full: &str) -> Result<Value> {
    let l = crate::rulelang::cache::layers(p, layers::personal().as_ref());
    let e = l.get(full).ok_or_else(|| {
        let known: Vec<&str> = l.rules.iter().map(|r| r.full.as_str()).collect();
        Error::new(
            Code::NotFound,
            format!("{full} isn't a rule in effect: {}", known.join(", ")),
        )
        .with("rule", full)
        .with("rules", &known)
    })?;
    Ok(json!({
        "rule": &*e.rule,
        "full": e.full,
        "layer": e.full.rsplit_once(':').map_or("", |(l, _)| l),
        "path": e.path,
        "weight_now": e.weight,
        "severity_now": e.severity.as_str(),
        "locked": e.locked,
        "mandatory": e.mandatory(),
        "revision": p.revision,
    }))
}

/// Each laid-out block of `p`, laid out as its files stand.
fn laid_blocks(p: &Project) -> Vec<(&crate::design::BlockFiles, crate::schem::Laid)> {
    p.conn
        .blocks
        .values()
        .filter(|b| matches!(&b.layout, Some(Ok(_))))
        .filter_map(|b| {
            crate::schem::lay(p, b, None, &[], ryusch::input::Relayout::None)
                .ok()
                .map(|l| (b, l))
        })
        .collect()
}

/// What a rule write would change, written nowhere: every laid-out
/// block's sheets judged under the rules in effect and under those the
/// write leaves (`writes` over the project), each sheet's score and
/// penalty before and after, and the rule findings that come and go
/// (matched by code, sheet and what they name). As `lint configure
/// --dry-run` answers.
fn tried(session: &mut Session, writes: &crate::write::Writes, r: Option<&Rule>) -> Result<Value> {
    let after = crate::write::proposed_with(session, writes, &[])?;
    // A board's lint moves only when a board rule came, went or changed.
    let board_rules = |p: &Project| -> Vec<_> {
        (layers::Layers::of(p, None).rules.into_iter())
            .filter(|e| e.board())
            .map(|e| (e.full, e.rule, e.weight, e.severity.as_str()))
            .collect()
    };
    let boards = if board_rules(session.project()) == board_rules(&after) {
        None
    } else {
        Some(crate::board::lint::cmd::tried(session, &after)?)
    };
    let p = session.project();
    let (now, then) = (
        layers::Layers::of(p, None),
        layers::Layers::of(&after, None),
    );
    let mut blocks = Vec::new();
    for (b, laid) in laid_blocks(p) {
        let f0 = crate::rulelang::block_findings_with(p, b, &laid, &now);
        let f1 = crate::rulelang::block_findings_with(p, b, &laid, &then);
        // One lint for both: the layout is the same (#1892).
        let (_, lint) = crate::schem::lint(&laid, &crate::lint::prefs(p));
        let (s0, s1) = (
            crate::rulelang::scored(lint.clone(), &f0),
            crate::rulelang::scored(lint, &f1),
        );
        let same = |a: &crate::rulelang::Found, b: &crate::rulelang::Found| {
            a.code == b.code && a.sheet == b.sheet && a.refs == b.refs
        };
        let mut sheets = Vec::new();
        for (before, after) in s0.iter().zip(&s1) {
            let came: Vec<Value> = f1
                .iter()
                .filter(|f| f.sheet == after.sheet && !f0.iter().any(|g| same(f, g)))
                .map(crate::rulelang::finding_json)
                .collect();
            let went: Vec<Value> = f0
                .iter()
                .filter(|f| f.sheet == before.sheet && !f1.iter().any(|g| same(f, g)))
                .map(crate::rulelang::finding_json)
                .collect();
            let name = laid
                .outcome
                .layout
                .sheets
                .get(&after.sheet)
                .map_or_else(|| after.sheet.clone(), |s| s.name.clone());
            sheets.push(json!({
                "sheet": after.sheet,
                "name": name,
                "before": {"score": before.score, "penalty": before.penalty},
                "after": {"score": after.score, "penalty": after.penalty},
                "came": came,
                "went": went,
            }));
        }
        blocks.push(json!({"block": b.id, "sheets": sheets}));
    }
    let mut v = json!({
        "dry_run": true,
        "rule": r,
        "blocks": blocks,
        "faults": crate::fault::list(&then.faults),
        "revision": p.revision,
    });
    if let Some(b) = boards {
        v["boards"] = b;
    }
    Ok(v)
}

/// `lint.rule.test`: one rule, by its full ID or as JSON (taken as a
/// project rule), judged over every laid-out block, at least a warning
/// even when it is off; its faults instead where it doesn't judge. A
/// board rule is judged over every board, or over `board` alone.
pub fn test(session: &mut Session, rule_or_full: &Value, board: Option<&str>) -> Result<Value> {
    let p = session.project();
    let e = match rule_or_full {
        Value::String(full) => {
            let l = crate::rulelang::cache::layers(p, layers::personal().as_ref());
            match l.get(full) {
                Some(e) => e.clone(),
                None => return Err(found(p, full).err().unwrap_or_else(|| usage(full.clone()))),
            }
        }
        v => match judged(v) {
            Ok(r) => crate::rulelang::Effective::project(r),
            Err(e) => {
                return Ok(json!({
                    "findings": [],
                    "faults": crate::fault::list(&[crate::fault::Fault {
                        severity: crate::fault::Severity::Error,
                        error: e,
                    }]),
                }));
            }
        },
    };
    if e.board() {
        return crate::board::lint::cmd::test(session, board, &e);
    }
    if board.is_some() {
        return Err(usage(format!(
            "{} asks for a sheet's things, not a board's: `lint rule test` judges it",
            e.full
        )));
    }
    let mut e = e;
    if matches!(e.severity, rule::Severity::Off | rule::Severity::Preference) {
        e.severity = rule::Severity::Warning;
    }
    let one = layers::Layers {
        rules: vec![e.clone()],
        faults: Vec::new(),
    };
    let mut findings = Vec::new();
    for (b, laid) in laid_blocks(p) {
        let found = crate::rulelang::block_findings_with(p, b, &laid, &one);
        // The one rule's findings only, not the built-ins' that
        // judge_block adds (ryueda 18.E).
        findings.extend(
            found
                .iter()
                .filter(|f| crate::correct::rule(&f.code).is_none())
                .map(|f| {
                    let mut v = crate::rulelang::finding_json(f);
                    v["block"] = json!(b.id);
                    v
                }),
        );
    }
    Ok(json!({
        "full": e.full,
        "rule": &*e.rule,
        "findings": findings,
        "faults": [],
        "revision": p.revision,
    }))
}

/// A rule's ID made from `text`: lower case, words joined by `_`, at most
/// 40 characters, a letter first; `_2`, `_3`, … where `taken` has it.
fn slug(text: &str, taken: &dyn Fn(&str) -> bool) -> String {
    let mut s = String::new();
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            s.push(c.to_ascii_lowercase());
        } else if !s.ends_with('_') && !s.is_empty() {
            s.push('_');
        }
        if s.len() >= 40 {
            break;
        }
    }
    let mut s = s.trim_end_matches('_').to_owned();
    if !s.starts_with(|c: char| c.is_ascii_lowercase()) {
        s = format!("rule_{s}").trim_end_matches('_').to_owned();
    }
    let mut out = s.clone();
    let mut n = 2;
    while taken(&out) {
        out = format!("{s}_{n}");
        n += 1;
    }
    out
}

/// What a sheet's reference asks a rule to select: a component by its
/// designator, a net by its name.
fn drawn(p: &Project, r: &str) -> Option<(crate::query::Kind, Value)> {
    let x = crate::refs::resolve(p, r).ok()?;
    let block = crate::id::Id::parse(&x.block, "block")
        .ok()
        .and_then(|b| p.conn.blocks.get(&b));
    let leaf = x.owner.rsplit('/').next().unwrap_or_default();
    Some(match x.kind {
        crate::refs::Kind::Component => {
            let name = block
                .and_then(|b| {
                    crate::id::Id::parse(leaf, "component")
                        .ok()
                        .and_then(|c| b.components.get(&c))
                })
                .and_then(|c| c.item.as_ref().ok())
                .and_then(|c| c.refdes.clone())
                .unwrap_or_else(|| leaf.to_owned());
            (crate::query::Kind::Component, json!({"part": name}))
        }
        crate::refs::Kind::Net => {
            let name = block
                .and_then(|b| {
                    crate::id::Id::parse(leaf, "net")
                        .ok()
                        .and_then(|n| b.nets.get(&n))
                })
                .and_then(|n| n.item.as_ref().ok())
                .map_or_else(|| leaf.to_owned(), |n| n.name.clone());
            (crate::query::Kind::Net, json!({"net": name}))
        }
        _ => return None,
    })
}

/// A rule's start from a recorded review finding (`<finding>` or
/// `<review>/<finding>`): its message as `what`, an ID from that, the
/// review as `why`, and a `select` of what it names, those of the first
/// ref's kind (components by designator, nets by name).
pub fn from_comment(p: &Project, layer: &Layer, finding: &str) -> Result<Value> {
    let (review, fid) = match finding.split_once('/') {
        Some((r, f)) => (Some(r), f),
        None => (None, finding),
    };
    let rec = p
        .reviews
        .iter()
        .filter(|(id, _)| review.is_none_or(|r| id.as_str() == r))
        .filter_map(|(id, l)| Some((id, l.item.as_ref().ok()?.findings.get(fid)?)))
        .next()
        .ok_or_else(|| {
            Error::new(
                Code::NotFound,
                format!("no review records finding {finding}"),
            )
            .with("reference", finding)
        })?;
    let (rid, f) = rec;
    let mut kind = None;
    let mut terms = Vec::new();
    for r in &f.refs {
        let Some((k, term)) = drawn(p, r) else {
            continue;
        };
        if *kind.get_or_insert(k) == k {
            terms.push(term);
        }
    }
    let Some(kind) = kind else {
        return Err(Error::new(
            Code::InvalidParam,
            format!("finding {finding} names no component or net a rule can select"),
        )
        .with("param", "from_comment"));
    };
    let l = layers::Layers::of(p, None);
    let id = slug(&f.message, &|id: &str| l.get(&layer.full(id)).is_some());
    Ok(json!({
        "id": id,
        "what": f.message,
        "why": format!("From review finding {rid}/{fid}"),
        "select": {"all": [{"kind": kind}, {"any": terms}]},
    }))
}

/// The refusal of a rule started from what was said, with no `require`;
/// on a `board`, it names what the kind `start` selects can be asked.
fn unsaid(start: &Value, board: bool) -> Error {
    let m = "a finding says what is wrong, not what to test: give --require";
    let select = serde_json::from_value::<crate::query::Query>(start["select"].clone()).ok();
    match select.as_ref().and_then(rule::kind_of).filter(|_| board) {
        Some(k) => {
            let of = crate::rulelang::require::judging(k);
            usage(format!("{m}. Of a {}: {}", k.as_str(), of.join(", "))).with("wanted", of)
        }
        None => usage(m),
    }
}

/// What a comment's board pin asks a rule to select: its kind and the term
/// that names it. A track, a via or a pour is known by its net: its ID
/// goes when it is drawn again.
fn pinned(p: &Project, r: &str) -> Option<(crate::query::Kind, Value)> {
    use crate::query::Kind;
    let (board, rest) = r.split_once(':')?;
    let b = p.boards.get(&crate::id::Id::parse(board, "board").ok()?)?;
    if let Some(net) = rest.strip_prefix("net:") {
        return Some((Kind::Net, json!({"net": net})));
    }
    let id = |t: &str| crate::id::Id::parse(t, "object").ok();
    let net_of = |net: &str| json!({"net": net});
    if let Some(t) = rest.strip_prefix("track/") {
        let t = b.tracks.get(&id(t)?)?.item.as_ref().ok()?;
        return Some((Kind::Track, net_of(t.net.as_str())));
    }
    if let Some(v) = rest.strip_prefix("via/") {
        let v = b.vias.get(&id(v)?)?.item.as_ref().ok()?;
        return Some((Kind::Via, net_of(v.net.as_str())));
    }
    if let Some(v) = rest.strip_prefix("pour/") {
        let v = b.pours.get(&id(v)?)?.item.as_ref().ok()?;
        return Some((Kind::Pour, net_of(v.net.as_str())));
    }
    // A pad is its part's; a drawing has no name a rule asks for.
    let part = rest.split_once('/').map_or(rest, |x| x.0);
    let known = !["drawing", "hole", "keepout", "room", "slot", "text"].contains(&part);
    (known && !part.is_empty()).then(|| (Kind::Part, json!({"part": part})))
}

/// A rule's start from a comment: its text as `what`, what it is pinned to
/// as `select`, those of the first pin's kind, and the comment as
/// `evidence`. A comment pinned to a board starts a board rule.
fn of_comment(p: &Project, layer: &Layer, comment: &str) -> Result<(Value, bool)> {
    let missing = || {
        Error::new(Code::NotFound, format!("there is no comment {comment}"))
            .with("reference", format!("comment/{comment}"))
    };
    let id = crate::id::Id::parse(comment, "comment").map_err(|_| missing())?;
    let c = p.comments.get(&id).ok_or_else(missing)?;
    let c = c.item.as_ref().map_err(Clone::clone)?;
    let mut board = false;
    let refs: Vec<&str> = c
        .pins
        .iter()
        .filter_map(|x| x.reference.as_deref())
        .collect();
    let mut kind = None;
    let mut terms = Vec::new();
    for r in &refs {
        let on_board = pinned(p, r);
        let is = on_board.is_some();
        let Some((k, term)) = on_board.or_else(|| drawn(p, r)) else {
            continue;
        };
        if kind.is_none() {
            board = is;
        }
        if *kind.get_or_insert(k) == k && !terms.contains(&term) {
            terms.push(term);
        }
    }
    let Some(kind) = kind else {
        let why = if refs.is_empty() {
            "is pinned to an area, or to nothing: an area names nothing a rule can select. \
             Pin the parts or nets it means, or give the rule's select"
        } else {
            "is pinned to nothing a rule can select: a part, a net, a track, a via, a pour, \
             or a sheet's component"
        };
        return Err(
            Error::new(Code::InvalidParam, format!("comment {comment} {why}"))
                .with("param", "from_comment"),
        );
    };
    let what = c.text.lines().next().unwrap_or_default().trim();
    let l = layers::Layers::of(p, None);
    let id = slug(what, &|id: &str| l.get(&layer.full(id)).is_some());
    let v = json!({
        "id": id,
        "what": what,
        "why": format!("From comment {comment}"),
        "select": {"all": [{"kind": kind}, {"any": terms}]},
        "evidence": [format!("comment/{comment}")],
    });
    Ok((v, board))
}

/// A finding as a rule's test case expects it: code, rule and refs.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Expected {
    pub code: String,
    pub rule: String,
    #[serde(default)]
    pub refs: Vec<String>,
}

/// A case's `expect.json`.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Expect {
    findings: Vec<Expected>,
}

/// One case of rule `e`: its project loaded, every block laid out (every
/// board checked, for a board rule) and
/// judged under the case's own rules and `e`, `e`'s findings against
/// `expect.json` (a multiset by code, rule and refs).
fn case(root: &std::path::Path, e: &crate::rulelang::Effective, name: &str) -> Value {
    let dir = root.join(name);
    let fail = |why: String| json!({"case": name, "pass": false, "error": why});
    if !dir.is_dir() {
        return fail(format!("{} isn't a folder", dir.display()));
    }
    let expect: Expect = match std::fs::read(dir.join("expect.json"))
        .map_err(|e| e.to_string())
        .and_then(|b| serde_json::from_slice(&b).map_err(|e| e.to_string()))
    {
        Ok(x) => x,
        Err(why) => return fail(format!("expect.json: {why}")),
    };
    let p = match Project::load(&dir) {
        Ok(p) => p,
        Err(err) => return fail(err.message),
    };
    let mut l = layers::Layers::of(&p, None);
    l.rules.retain(|r| r.full != e.full);
    let mut e = e.clone();
    if e.severity == rule::Severity::Off {
        e.severity = rule::Severity::Warning;
    }
    l.rules.push(e.clone());
    let mut got = Vec::new();
    for b in p.conn.blocks.values() {
        let Ok(laid) = crate::schem::lay(&p, b, None, &[], ryusch::input::Relayout::None) else {
            continue;
        };
        let found = crate::rulelang::block_findings_with(&p, b, &laid, &l);
        got.extend(
            found
                .into_iter()
                .filter(|f| f.details["rule"] == e.full.as_str())
                .map(|f| {
                    let mut refs = f.refs.clone();
                    refs.sort();
                    Expected {
                        code: f.code,
                        rule: e.full.clone(),
                        refs,
                    }
                }),
        );
    }
    for b in p.boards.values().filter(|_| e.board()) {
        let found = crate::board::drc::check(&p, b)
            .and_then(|c| crate::board::lint::asked(&p, b, &c, &[&e]));
        match found {
            Ok(found) => got.extend(found.into_iter().map(|f| {
                let mut refs = f.refs.clone();
                refs.sort();
                Expected {
                    code: crate::board::lint::called(&f),
                    rule: e.full.clone(),
                    refs,
                }
            })),
            Err(err) => return fail(format!("board {}: {}", b.id, err.message)),
        }
    }
    let mut want = expect.findings;
    for w in &mut want {
        w.refs.sort();
    }
    got.sort();
    want.sort();
    // What each side has beyond the other, counting repeats.
    let beyond = |a: &[Expected], b: &[Expected]| -> Vec<Expected> {
        let mut rest = b.to_vec();
        a.iter()
            .filter(|x| match rest.iter().position(|y| y == *x) {
                Some(i) => {
                    rest.remove(i);
                    false
                }
                None => true,
            })
            .cloned()
            .collect()
    };
    let (missing, extra) = (beyond(&want, &got), beyond(&got, &want));
    json!({
        "case": name,
        "pass": missing.is_empty() && extra.is_empty(),
        "missing": missing,
        "extra": extra,
    })
}

/// `lint.test`: each rule's test cases (all file rules', or `rules`'
/// by full ID), each case `<rule's folder>/<id>.test/<case>/` named in
/// its `examples`; `check_failed` when any case fails.
pub fn lint_test(p: &Project, rules: &[String]) -> Result<Value> {
    let l = layers::Layers::of(p, None);
    for full in rules {
        found(p, full)?;
    }
    let mut out = Vec::new();
    for e in &l.rules {
        if !rules.is_empty() && !rules.contains(&e.full) {
            continue;
        }
        let folder = e.path.rsplit_once('/').map_or("", |(d, _)| d);
        let root = p
            .root
            .join(folder)
            .join(format!("{}{}", e.rule.id, rule::TESTS));
        let cases: Vec<Value> = e.rule.examples.iter().map(|c| case(&root, e, c)).collect();
        out.push(json!({"full": e.full, "cases": cases}));
    }
    let failed = out
        .iter()
        .flat_map(|r| r["cases"].as_array().cloned().unwrap_or_default())
        .filter(|c| c["pass"] != true)
        .count();
    if failed > 0 {
        return Err(Error::new(
            Code::CheckFailed,
            format!("{failed} rule test case(s) failed"),
        )
        .with("rules", &out));
    }
    Ok(json!({"rules": out, "revision": p.revision}))
}
