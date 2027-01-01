//! `mfg.check` and `mfg.profiles` (ryumfg 1, design 1820). A check only
//! reads: it writes nothing, and nothing else runs it.

use crate::doc::files::PartKind;
use crate::doc::id::Id;
use crate::doc::manufacture::{ManufactureFile, methods};
use crate::doc::project::Part;
use crate::error::{Code, Error, Result};
use crate::mfg::profile::{self, Entry, Profile};
use crate::session::Session;
use crate::units::Unit;
use ryu_session::job::Phase;
use ryukei::interval::Interval;
use ryumfg::{ALLOWANCE, Finding, Judged, Severity, Verdict};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// How many of a finding's names are listed unless all are asked for.
const LISTED: usize = 10;

/// What the profiles and design 1820 name that no rule judges yet.
const NOT_COVERED: [(&str, &[&str]); 1] = [(
    "cnc",
    &[
        "inner_edge_radius",
        "wall_thickness",
        "slot_depth",
        "tool_reach",
    ],
)];

/// What `mfg.check` is asked.
#[derive(Clone, Debug, Default)]
pub struct Ask {
    /// None: every part that states a process.
    pub part: Option<String>,
    /// Tried for the part, in place of its file's.
    pub process: Option<String>,
    pub method: Option<String>,
    pub profile: Option<String>,
    /// Every name of every finding.
    pub all: bool,
    pub rev: Option<String>,
}

/// How one part went.
struct Judgement {
    row: Value,
    rules: Vec<Value>,
    findings: Vec<Value>,
    verdict: Verdict,
    /// How many places no rule judged.
    unjudged: usize,
}

/// `mfg.check`: `check_failed` with the report when a finding is an error.
pub fn check(session: &mut Session, ask: &Ask) -> Result<Value> {
    let profile = profile::resolve(ask.profile.as_deref().unwrap_or(profile::GENERIC))?;
    against(session, ask, &profile)
}

/// [`check`] against `profile`, whatever `ask` names.
pub fn against(session: &mut Session, ask: &Ask, profile: &Profile) -> Result<Value> {
    let (commit, s) = session.at(ask.rev.as_deref())?;
    let unit = s.project().manifest.default_unit;
    let (parts, unstated) = asked(s, ask)?;
    let job = s.job().clone();
    let stage = job.begin(Phase::Check, "parts", parts.len());
    let (mut rows, mut rules, mut findings) = (Vec::new(), Vec::new(), Vec::new());
    let mut not_covered: BTreeSet<&str> = BTreeSet::new();
    let mut worst: Option<Verdict> = None;
    let mut unjudged = 0;
    for (id, file) in &parts {
        stage.step(|| id.to_string())?;
        let j = judge(s, id, file, profile, ask.all, unit)?;
        if let Some(p) = &file.process {
            let of = NOT_COVERED.iter().find(|(q, _)| q == p);
            not_covered.extend(of.into_iter().flat_map(|(_, w)| w.iter()));
        }
        worst = Some(worst.map_or(j.verdict, |w| w.min(j.verdict)));
        unjudged += j.unjudged;
        rows.push(j.row);
        rules.extend(j.rules);
        findings.extend(j.findings);
    }
    let count = |k: &str, v: &str| findings.iter().filter(|f| f[k] == v).count();
    let errors = count("severity", "error");
    let mut report = json!({
        "passed": errors == 0,
        "errors": errors,
        "warnings": count("severity", "warning"),
        "cannot_say": count("verdict", "cannot_say"),
        "verdict": worst.map(word),
        "message": summary(worst, parts.len(), unjudged),
        "profile": profile.name,
        "allowance_m": ALLOWANCE,
        "parts": rows,
        "rules": rules,
        "not_covered": not_covered,
        "findings": findings,
    });
    if ask.part.is_none() {
        report["unstated"] = json!({"count": unstated.len(), "parts": unstated});
    }
    if let Some(c) = commit {
        report["commit"] = json!(c);
    }
    if errors > 0 {
        // An error's details get no siblings of their own.
        crate::measure::with_units(&mut report, unit, &[]);
        return Err(Error {
            code: Code::CheckFailed,
            message: format!("{errors} manufacturing error(s)"),
            details: report,
        });
    }
    Ok(report)
}

/// A part and how it is made.
type Made = (Id, ManufactureFile);

/// The parts to judge, each with how it is made, and those left out for
/// not saying.
fn asked(s: &mut Session, ask: &Ask) -> Result<(Vec<Made>, Vec<Id>)> {
    let Some(part) = &ask.part else {
        if let Some(p) = [("process", &ask.process), ("method", &ask.method)]
            .iter()
            .find(|(_, v)| v.is_some())
        {
            let why = format!("--{} is tried on one part: name it", p.0);
            return Err(Error::new(Code::InvalidParam, why).with("param", p.0));
        }
        let ids: Vec<Id> = s.project().parts.keys().cloned().collect();
        let (mut out, mut unstated) = (Vec::new(), Vec::new());
        for id in ids {
            if !made(s, &id)? {
                continue;
            }
            let file = crate::manufacture::current(s, &id)?;
            match file.process {
                Some(_) => out.push((id, file)),
                None => unstated.push(id),
            }
        }
        return Ok((out, unstated));
    };
    let id = crate::part::part_id(part)?;
    let p = s.project().part(&id)?;
    if crate::part::part_kind(p) == PartKind::Assembly {
        let places = placed(s, &id)?;
        let why = format!("{id} is an assembly: check the parts it places, one at a time");
        return Err(Error::new(Code::InvalidParam, why)
            .with("param", "part")
            .with("part", &id)
            .with("places", places));
    }
    if !made(s, &id)? {
        let why = format!("{id} is bought, not made: there is nothing to check");
        return Err(Error::new(Code::InvalidParam, why)
            .with("param", "part")
            .with("part", &id));
    }
    let mut file = crate::manufacture::current(s, &id)?;
    if let Some(p) = &ask.process {
        if file.process.as_ref() != Some(p) {
            file.set("method", None)?;
        }
        file.set("process", Some(p.clone()))?;
    }
    if let Some(m) = &ask.method {
        file.set("method", Some(m.clone()))?;
        file.check_method()?;
    }
    Ok((vec![(id, file)], Vec::new()))
}

/// Whether `id` is a part somebody makes: no assembly, no component part
/// and none its properties say is bought.
fn made(s: &Session, id: &Id) -> Result<bool> {
    let p: &Part = s.project().part(id)?;
    let bought = || {
        ryupdm::props::read(&s.files(), id)
            .is_ok_and(|p| p.values.get("make_buy").and_then(Value::as_str) == Some("buy"))
    };
    Ok(crate::part::part_kind(p) != PartKind::Assembly
        && crate::components::component_of(p).is_none()
        && !bought())
}

/// This project's made parts an assembly places, at any depth.
fn placed(s: &mut Session, id: &Id) -> Result<Vec<Id>> {
    let model = s.model(id, &crate::doc::assembly::Rev::Working)?;
    let ids: BTreeSet<Id> = model.occurrences.iter().map(|o| o.part.clone()).collect();
    let made = |i: &Id| made(s, i).unwrap_or(false);
    Ok(ids.into_iter().filter(made).collect())
}

/// What `profile` holds `rule` to, as the rules read it.
pub fn limits(profile: &Profile, process: &str, rule: &str) -> Vec<ryumfg::Entry> {
    use crate::doc::mfg_profile::Level;
    entries(profile, process, rule)
        .iter()
        .map(|e| ryumfg::Entry {
            limit: e.limit.clone(),
            level: match e.file.level {
                Level::Least => ryumfg::Level::Least,
                Level::Advised => ryumfg::Level::Advised,
            },
            bound: profile::bound(e.file.bound),
            what: e.file.what.clone(),
        })
        .collect()
}

/// One part against its process's rules.
fn judge(
    s: &mut Session,
    part: &Id,
    file: &ManufactureFile,
    profile: &Profile,
    all: bool,
    unit: Unit,
) -> Result<Judgement> {
    let mut j = Judgement {
        row: json!({"part": part}),
        rules: Vec::new(),
        findings: Vec::new(),
        verdict: Verdict::Clear,
        unjudged: 0,
    };
    let method = file.method.as_deref();
    let Some(process) = file.process.as_deref() else {
        j.findings.push(intent_missing(s, part));
        j.finish(Verdict::CannotSay);
        return Ok(j);
    };
    j.row["process"] = json!(process);
    if method.is_some() {
        j.row["method"] = json!(method);
    }
    let rules = ryumfg::rules(process);
    if rules.is_empty() {
        let why = "no rules for this process yet";
        j.findings.push(json!({
            "id": finding_id("mfg_cannot_say", part, &[process, why]),
            "code": "mfg_cannot_say", "severity": "warning", "verdict": "cannot_say",
            "part": part, "reason": why,
            "message": format!("{part} is made by {process}: {why}"),
        }));
        j.finish(Verdict::CannotSay);
        return Ok(j);
    }
    let limits = |rule: &str| limits(profile, process, rule);
    // Gaps are only looked for as wide as a rule asks about.
    let slot = rules
        .iter()
        .find(|r| r.name == "slot_width" && r.applies(method))
        .and_then(|r| ryumfg::widest_slot(&limits(r.name)));
    let facts = super::facts::measure(s, part, slot)?;
    let mut raws = Vec::new();
    let mut verdict = Verdict::Clear;
    // Places no rule judges, each reason's once however many rules say it.
    let mut unjudged: BTreeMap<&str, usize> = BTreeMap::new();
    let mut by_method = Vec::new();
    for r in rules {
        let mut row = json!({"part": part, "rule": r.name});
        if !r.applies(method) {
            row["verdict"] = json!("not_applicable");
            row["why"] = json!(format!(
                "it isn't for a {} part",
                method.unwrap_or_default()
            ));
            j.rules.push(row);
            continue;
        }
        let out = (r.run)(&facts, &limits(r.name));
        row["judged"] = json!(out.judged);
        // A part that is clear of it is clear however it is made.
        let open = r.by_method && method.is_none() && out.verdict() != Verdict::Clear;
        if out.idle() {
            row["verdict"] = json!("not_applicable");
        } else if open {
            row["verdict"] = json!("cannot_say");
            verdict = verdict.min(Verdict::CannotSay);
        } else {
            row["verdict"] = json!(word(out.verdict()));
            verdict = verdict.min(out.verdict());
        }
        if !out.skipped.is_empty() {
            for (why, n) in &out.skipped {
                let most = unjudged.entry(why).or_default();
                *most = (*most).max(*n);
            }
            let rows = out.skipped.iter();
            row["not_judged"] = rows
                .map(|(why, n)| {
                    let mut row = json!({"why": why, "count": n});
                    if let Some(places) = out.places.get(why) {
                        list(&mut row, places, all);
                    }
                    row
                })
                .collect();
        }
        j.rules.push(row);
        match open {
            true => by_method.push(r.name),
            false => raws.extend(out.raws),
        }
    }
    if !by_method.is_empty() {
        j.findings.push(method_missing(part, process, &by_method));
    }
    let unjudged: usize = unjudged.values().sum();
    if unjudged > 0 {
        j.row["not_judged"] = json!(unjudged);
        j.unjudged = unjudged;
    }
    for f in ryumfg::fold(raws) {
        j.findings.push(finding(
            part,
            &f,
            entries(profile, process, f.rule),
            all,
            unit,
        ));
    }
    j.finish(verdict);
    Ok(j)
}

/// Where the places counted in `row` are: the first few, unless all are
/// asked for, and how many more there are.
fn list(row: &mut Value, places: &[ryumfg::Place], all: bool) {
    let n = if all { places.len() } else { LISTED };
    let one = |p: &ryumfg::Place| json!({"of": p.members, "at_m": p.at});
    row["places"] = places.iter().take(n).map(one).collect();
    if places.len() > n {
        row["more"] = json!(places.len() - n);
    }
}

impl Judgement {
    fn finish(&mut self, v: Verdict) {
        self.verdict = v;
        self.row["verdict"] = json!(word(v));
    }
}

fn entries<'a>(p: &'a Profile, process: &str, rule: &str) -> &'a [Entry] {
    p.limits
        .get(&(process.to_owned(), rule.to_owned()))
        .map_or(&[], Vec::as_slice)
}

fn word(v: Verdict) -> &'static str {
    match v {
        Verdict::Fault => "fault",
        Verdict::CannotSay => "cannot_say",
        Verdict::Clear => "clear",
    }
}

fn summary(v: Option<Verdict>, parts: usize, unjudged: usize) -> String {
    let what = match v {
        None => return "no part states a process, so nothing was checked".into(),
        Some(Verdict::Clear) => {
            "clear of these rules; `not_covered` lists what none of them judges"
        }
        Some(Verdict::Fault) => "past a limit: see `findings`",
        Some(Verdict::CannotSay) => "nothing past a limit, but some can't be said: see `findings`",
    };
    // A count of what was let go stands beside every verdict.
    let left = match unjudged {
        0 => String::new(),
        1 => "; 1 place isn't judged: see `not_judged` in `rules`".to_owned(),
        n => format!("; {n} places aren't judged: see `not_judged` in `rules`"),
    };
    match parts {
        1 => format!("{what}{left}"),
        n => format!("{n} parts: {what}{left}"),
    }
}

/// The first 16 hex digits of BLAKE3 over a tag, the code, the part and
/// the names, sorted: the same finding has the same ID after a rebuild.
fn finding_id(code: &str, part: &Id, names: &[&str]) -> String {
    let mut names = names.to_vec();
    names.sort_unstable();
    let mut h = blake3::Hasher::new();
    for t in ["ryucad.mfg-finding.1", code, part.as_str()]
        .iter()
        .chain(&names)
    {
        h.update(t.as_bytes());
        h.update(&[0]);
    }
    h.finalize().to_hex()[..16].to_owned()
}

/// The middle of a range, as a message gives it.
fn mid(x: Interval) -> f64 {
    (x.lo() + x.hi()) / 2.0
}

fn finding(part: &Id, f: &Finding, limits: &[Entry], all: bool, unit: Unit) -> Value {
    let limit = f.limit.and_then(|l| Some((l, limits.get(l.index)?)));
    let what = limit.and_then(|(_, e)| e.file.what.as_deref());
    let code = match f.verdict {
        Verdict::CannotSay => "mfg_cannot_say".to_owned(),
        _ => format!("mfg_{}", f.rule),
    };
    // Which of a hole's lengths it is tells two findings of one hole
    // apart; which rule and why, two it can't say.
    let mut names: Vec<&str> = f.members.iter().map(String::as_str).collect();
    names.extend(what);
    if f.verdict == Verdict::CannotSay {
        names.extend([f.rule, f.reason.as_str()]);
    }
    let mut v = json!({
        "id": finding_id(&code, part, &names),
        "code": code,
        "severity": if f.severity == Severity::Error { "error" } else { "warning" },
        "verdict": word(f.verdict),
        "rule": f.rule,
        "part": part,
        "features": f.features,
        "count": f.count,
        "message": message(f, limit, unit),
        "of": &f.members[..if all { f.members.len() } else { f.members.len().min(LISTED) }],
    });
    if !all && f.members.len() > LISTED {
        v["more"] = json!(f.members.len() - LISTED);
    }
    if !f.reason.is_empty() {
        v["reason"] = json!(f.reason);
    }
    if let Some(p) = f.at {
        v["at_m"] = json!(p);
    }
    if !f.measured.is_empty() {
        let mut m = json!({});
        for (k, x) in &f.measured {
            if k.ends_with("_deg") {
                m[*k] = json!(mid(*x));
                continue;
            }
            m[format!("{k}_m")] = json!(mid(*x));
            // Bounds wide enough to matter are shown.
            if x.hi() - x.lo() > ALLOWANCE {
                m[format!("{k}_bounds_m")] = json!([x.lo(), x.hi()]);
            }
        }
        if f.each_side {
            m["each_side"] = json!(true);
        }
        v["measured"] = m;
    }
    if let Some((l, e)) = limit {
        v["limit"] = json!({
            "value_m": mid(l.value),
            "rule": e.file.value.to_json(),
            "bound": e.file.bound.as_str(),
            "level": e.file.level.as_str(),
            "profile": e.profile,
            "source": e.file.source,
            "read": e.file.read,
        });
    }
    v
}

/// A size whose bounds are farther apart than this share of it isn't given
/// as one number.
const LOOSE: f64 = 0.01;

/// One sentence: what is measured, and what the profile wants.
fn message(f: &Finding, limit: Option<(Judged, &Entry)>, unit: Unit) -> String {
    let length = |m: f64| {
        let v = json!((m * 1e8).round() / 1e8);
        let text = crate::measure::length_text(&v, unit);
        text.and_then(|t| t.as_str().map(str::to_owned))
            .unwrap_or_default()
    };
    let noun = match f.rule {
        "inner_corner_radius" => ("an inner corner", "inner corners"),
        "slot_width" => ("a gap", "gaps"),
        _ => ("a hole", "holes"),
    };
    let whose = match (f.features.as_slice(), f.count) {
        ([], _) => String::new(),
        (some, 1) => format!("{} of {}", noun.0, some.join(", ")),
        (some, n) => format!("{n} {} of {}", noun.1, some.join(", ")),
    };
    if f.verdict == Verdict::CannotSay {
        // Which faces, so it can be seen what they are: a letter's, say.
        let faces = match f.members.as_slice() {
            [] => String::new(),
            [a] => format!(", {a}"),
            [a, b] => format!(", {a} and {b}"),
            [a, b, more @ ..] => format!(", {a}, {b} and {} more", more.len()),
        };
        let of = match whose.is_empty() {
            true => String::new(),
            false => format!(" ({whose}{faces})"),
        };
        return format!("{} can't be judged{of}: {}", f.rule, f.reason);
    }
    let size = |k: &str| {
        let of = f.measured.iter().find(|(n, _)| *n == k);
        of.map_or_else(String::new, |(_, x)| length(mid(*x)))
    };
    let sharp = f.measured.first().is_some_and(|(_, x)| x.hi() <= 0.0);
    let is = if f.count == 1 { "is" } else { "are" };
    let has = if f.count == 1 { "has" } else { "have" };
    let what = limit.and_then(|(_, e)| e.file.what.as_deref());
    let found = match (f.rule, what) {
        ("inner_corner_radius", _) if f.impossible => {
            return format!(
                "{whose} {is} sharp along every edge, with the part in the way of a tool along \
                 each: no milling tool can make that; round it or open it to one side, or have it \
                 made by spark erosion, broaching or filing"
            );
        }
        ("inner_corner_radius", _) => {
            let radius = match size("radius") {
                _ if sharp => "no radius".to_owned(),
                r => format!("a radius of {r}"),
            };
            let from = match f.each_side {
                true => " from each side",
                false => "",
            };
            format!("{whose}, {} deep{from}, {has} {radius}", size("depth"))
        }
        ("slot_width", _) => {
            // A gap seen where its faces aren't nearest is known from
            // above only.
            let of = |k: &str| f.measured.iter().find(|(n, _)| *n == k).map(|(_, x)| *x);
            let loose = of("width").filter(|x| x.hi() - x.lo() > LOOSE * x.hi());
            let wide = match loose {
                Some(x) => format!("{whose} {is} at most {} wide", length(x.hi())),
                None => format!("{whose} {is} {} wide", size("width")),
            };
            // The width is a tool's, which a slanting way across is short of.
            let wide = match of("straight") {
                Some(d) => format!("{wide} for a tool, {} straight across", length(mid(d))),
                None => wide,
            };
            let wide = match of("apart_deg").zip(of("off_deg")) {
                Some((a, b)) => format!(
                    "{wide}, between sides that only nearly face each other (their normals {} \
                     degrees apart, the way across {} off one)",
                    mid(a),
                    mid(b)
                ),
                None => wide,
            };
            match loose {
                Some(_) => format!("{wide}, and how much narrower isn't settled"),
                None => wide,
            }
        }
        ("drill_diameter", _) => format!("{whose} {is} {} across", size("diameter")),
        ("hole_depth", _) => format!(
            "{whose}, {} across, {is} {} deep, measured right through",
            size("diameter"),
            size("depth")
        ),
        (_, Some("plain")) => format!(
            "{whose}, tapped {}, {has} {} of plain wall below the thread",
            size("diameter"),
            size("plain")
        ),
        _ => format!(
            "{whose}, tapped {}, {has} {} of thread",
            size("diameter"),
            size("length")
        ),
    };
    let Some((l, e)) = limit else { return found };
    let verb = match e.file.level {
        crate::doc::mfg_profile::Level::Least => "takes",
        crate::doc::mfg_profile::Level::Advised => "advises",
    };
    let side = match l.bound {
        ryumfg::Bound::Min => "at least",
        ryumfg::Bound::Max => "at most",
    };
    let page = match f.rule {
        "inner_corner_radius" | "slot_width" => format!(" ({})", e.file.source),
        _ => String::new(),
    };
    format!(
        "{found}; {} {verb} {side} {}{page}",
        e.profile,
        length(mid(l.value))
    )
}

/// `mfg_cannot_say` for the rules that hold only some methods to their
/// limits, when the part breaks one and says no method: each it may be is
/// offered as a request to send as it is.
fn method_missing(part: &Id, process: &str, rules: &[&str]) -> Value {
    let why = "how the part is made decides it, and it says no method";
    let set = |m: &&str| {
        json!({"method": "manufacture.set",
            "params": {"part": part, "process": process, "method": m}})
    };
    json!({
        "id": finding_id("mfg_cannot_say", part, &[process, why]),
        "code": "mfg_cannot_say", "severity": "warning", "verdict": "cannot_say",
        "part": part, "reason": why, "rules": rules,
        "message": format!(
            "{} can't be judged: {part} says {process} but not whether it is {}",
            rules.join(" and "),
            methods(process).join(" or ")
        ),
        "fixes": methods(process).iter().map(set).collect::<Vec<_>>(),
    })
}

/// `mfg_intent_missing`: nothing is assumed, so the ways to say it are
/// offered, each a request to send as it is. A bent sheet's comes first,
/// as `manufacture.package` takes one for sheet metal.
fn intent_missing(s: &mut Session, part: &Id) -> Value {
    let bent = crate::manufacture::sheet_at(s, part, None)
        .ok()
        .and_then(std::result::Result::ok)
        .is_some_and(|v| crate::manufacture::bent(&v));
    let set = |process: &str, method: Option<&str>| {
        let mut params = json!({"part": part, "process": process});
        if let Some(m) = method {
            params["method"] = json!(m);
        }
        json!({"method": "manufacture.set", "params": params})
    };
    let mut fixes: Vec<Value> = ["cnc", "print"]
        .iter()
        .flat_map(|p| methods(p).iter().map(|m| set(p, Some(m))))
        .collect();
    let sheet = set("sheet_metal", None);
    let mut message = format!("{part} doesn't say how it is made, so no rule was run");
    if bent {
        fixes.insert(0, sheet);
        message.push_str("; it reads as a bent sheet, so sheet_metal is offered first");
    } else {
        fixes.push(sheet);
    }
    json!({
        "id": finding_id("mfg_intent_missing", part, &[]),
        "code": "mfg_intent_missing", "severity": "warning", "verdict": "cannot_say",
        "part": part, "message": message, "fixes": fixes,
    })
}

/// `mfg.profiles`: every profile, or one with each limit it judges by,
/// its base's filled in, and the file itself.
pub fn profiles(name: Option<&str>) -> Result<Value> {
    let Some(name) = name else {
        let rows = profile::names()
            .into_iter()
            .map(|n| {
                let p = profile::resolve(n)?;
                let own = p
                    .limits
                    .values()
                    .flatten()
                    .filter(|e| e.profile == n)
                    .count();
                Ok(json!({"name": n, "base": p.base, "limits": own}))
            })
            .collect::<Result<Vec<_>>>()?;
        return Ok(json!({"profiles": rows}));
    };
    let p = profile::resolve(name)?;
    let limits: Vec<Value> = p
        .limits
        .iter()
        .flat_map(|((process, check), es)| es.iter().map(move |e| (process, check, e)))
        .map(|(process, check, e)| {
            let mut v = e.file.to_json();
            v["process"] = json!(process);
            v["rule"] = json!(check);
            v["profile"] = json!(e.profile);
            v
        })
        .collect();
    Ok(json!({
        "name": p.name, "base": p.base, "limits": limits,
        "file": profile::file(name)?.to_json(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_list_of_places_is_cut_and_says_so() {
        let place = |k: usize| ryumfg::Place {
            members: vec![format!("a{k}"), "b".into()],
            at: [k as f64, 0.0, 0.0],
        };
        for (n, all, more) in [
            (3, false, 0),
            (LISTED, false, 0),
            (14, false, 4),
            (14, true, 0),
        ] {
            let places: Vec<_> = (0..n).map(place).collect();
            let mut row = json!({"count": n});
            list(&mut row, &places, all);
            assert_eq!(row["count"], json!(n));
            assert_eq!(row["places"].as_array().unwrap().len(), n - more);
            assert_eq!(row["more"].as_u64().unwrap_or(0) as usize, more);
        }
    }
}
