//! Requests on the project and its parts: info, create, delete, list, rebuild, the format check.

use crate::doc::assembly::Rev;
use crate::doc::files::{Feature, PartFile, PartKind};
use crate::doc::id::Id;
use crate::doc::project::{MANIFEST, feature_path, parameters_path, part_dir, part_path};
use crate::error::{Code, Error, Result};
use crate::part::{check_revision, order, part_id, part_kind, part_report};
use crate::proto::{Answer, Raw, VersionInfo};
use crate::session::Session;
use ryu_session::job::Phase;
use serde_json::{Value, json};
use std::fs;
use std::path::Path;

pub(crate) fn project_info(session: &Session) -> Value {
    let p = session.project();
    json!({
        "root": p.root,
        "default_unit": p.manifest.default_unit,
        "parts": p.parts.keys().collect::<Vec<_>>(),
        "version": VersionInfo::current(),
    })
}

pub(crate) fn part_create(session: &mut Session, part: &str, kind: Option<&str>) -> Result<Value> {
    let id = part_id(part)?;
    let kind = kind
        .map(PartKind::parse)
        .transpose()?
        .unwrap_or(PartKind::Part);
    if session.project().parts.contains_key(&id) {
        return Err(
            Error::new(Code::DuplicateId, format!("part {id} already exists")).with("part", &id),
        );
    }
    crate::pdm::check_not_retired(session.root(), &id)?;
    session.write_json(
        &part_path(session.root(), &id),
        &PartFile {
            kind,
            ..PartFile::default()
        }
        .to_json(),
    )?;
    session.reload()?;
    let revision = &session.project().part(&id)?.revision;
    Ok(json!({"part": id, "kind": kind.as_str(), "revision": revision}))
}

pub(crate) fn part_delete(
    session: &mut Session,
    part: &str,
    expected: Option<&str>,
) -> Result<Value> {
    let id = part_id(part)?;
    check_revision(session.project().part(&id)?, expected)?;
    // An assembly placing the part as it is would have nothing to place;
    // a release it places is read from history.
    let placed = &id;
    // So would a part inserting it at working (design 521).
    let users: Vec<(bool, String)> = session
        .project()
        .parts
        .iter()
        .flat_map(|(a, p)| {
            p.order()
                .iter()
                .filter_map(move |fid| match p.features.get(fid) {
                    Some(Ok(Feature::Instance(i)))
                        if i.part == *placed && i.rev == Rev::Working =>
                    {
                        Some((false, format!("{a}/{fid}")))
                    }
                    Some(Ok(Feature::Insert(i))) if i.part == *placed && i.rev == Rev::Working => {
                        Some((true, format!("{a}/{fid}")))
                    }
                    _ => None,
                })
        })
        .collect();
    if !users.is_empty() {
        let (inserts, instances): (Vec<_>, Vec<_>) = users.into_iter().partition(|(i, _)| *i);
        let instances: Vec<String> = instances.into_iter().map(|(_, u)| u).collect();
        let inserts: Vec<String> = inserts.into_iter().map(|(_, u)| u).collect();
        let mut said = Vec::new();
        if !instances.is_empty() {
            said.push(format!("assemblies place {id}: {}", instances.join(", ")));
        }
        if !inserts.is_empty() {
            said.push(format!("parts insert {id}: {}", inserts.join(", ")));
        }
        let mut e = Error::new(Code::HasDependents, said.join("; ")).with("part", &id);
        if !instances.is_empty() {
            e = e.with("instances", instances);
        }
        if !inserts.is_empty() {
            e = e.with("inserted_by", inserts);
        }
        return Err(e);
    }
    let dir = part_dir(session.root(), &id);
    let mine = format!("parts/{id}/");
    let files: Vec<String> = session
        .snapshot()
        .keys()
        .filter(|p| p.starts_with(&mine))
        .cloned()
        .collect();
    for rel in files {
        let at = rel
            .split('/')
            .fold(session.root().to_path_buf(), |p, s| p.join(s));
        session.remove_file(&at)?;
    }
    // A capture session (a batch's) keeps only its record of the removals:
    // the folder is the working files' until the batch writes.
    if !session.captures() {
        if dir.exists() {
            // no session: what the files leave on disk (empty folders, stray files) goes too
            fs::remove_dir_all(&dir).map_err(|e| Error::io(&dir, &e))?;
        }
        // A daemon sees its own removal whatever file events say (#263).
        crate::doc::source::note_written(&dir);
    }
    session.reload()?;
    Ok(json!({"part": id, "deleted": true}))
}

pub(crate) fn part_list(session: &Session) -> Value {
    let parts: Vec<Value> = session
        .project()
        .parts
        .values()
        .map(|p| {
            let kind = part_kind(p);
            let mut v = json!({"part": p.id, "kind": kind.as_str(),
                               "features": p.order().len(), "revision": p.revision});
            if let Err(e) = &p.file {
                v["error"] = json!(e);
            }
            // What its rebuild was, where this session built it at its
            // revision: a window lists 10,000 parts without asking each.
            if let Some((hash, failed)) = session.summary(&p.id) {
                v["hash"] = json!(hash);
                v["failed"] = json!(failed);
            }
            v
        })
        .collect();
    let (parts, uses_ms) = scratch_uses(session, parts);
    // What a window shows when it isn't told: the project's one root
    // assembly, else every part that isn't an assembly.
    let model = crate::assembly::shown_parts(session.project());
    let mut v = json!({ "parts": parts, "model": model });
    if let Some(ms) = uses_ms {
        v["uses_ms"] = json!(ms);
    }
    v
}

/// SCRATCH (ryucad 60.A, Task 1), never for main: `uses` on each part, as
/// `$RYUCAD_RUNTIME_DIR/uses` says: `fresh` counts every time, `kept` by
/// revision; anything else leaves it out. With how long it took.
fn scratch_uses(session: &Session, mut parts: Vec<Value>) -> (Vec<Value>, Option<f64>) {
    use std::collections::HashMap;
    use std::sync::Mutex;
    static KEPT: Mutex<Option<HashMap<(String, String), Value>>> = Mutex::new(None);
    let mode = std::env::var_os("RYUCAD_RUNTIME_DIR")
        .and_then(|d| fs::read_to_string(Path::new(&d).join("uses")).ok())
        .unwrap_or_default();
    if mode != "fresh" && mode != "kept" {
        return (parts, None);
    }
    let t = std::time::Instant::now();
    let mut kept = KEPT.lock().unwrap();
    let kept = kept.get_or_insert_with(HashMap::new);
    for (p, v) in session.project().parts.values().zip(&mut parts) {
        let key = (p.id.to_string(), v["revision"].to_string());
        let found = (mode == "kept").then(|| kept.get(&key).cloned()).flatten();
        let uses = found.unwrap_or_else(|| {
            let u = count_uses(session, p);
            kept.insert(key, u.clone());
            u
        });
        if uses.as_object().is_some_and(|o| !o.is_empty()) {
            v["uses"] = uses;
        }
    }
    (parts, Some(t.elapsed().as_secs_f64() * 1e3))
}

fn count_uses(session: &Session, p: &crate::doc::project::Part) -> Value {
    use ryupdm::structure::{Cache, Reader, driven_keys, occurrences_with};
    let mut cache = Cache::new();
    let mut reader = Reader::new(session, session.project(), None, None, &mut cache);
    let (placed, _) = occurrences_with(p, &mut |_, x| driven_keys(&mut reader, p, x));
    let mut n: std::collections::BTreeMap<String, u64> = Default::default();
    for o in placed {
        if !matches!(o.rev, Rev::Foreign { .. }) {
            *n.entry(o.part.to_string()).or_default() += 1;
        }
    }
    for f in p.features.values() {
        if let Ok(Feature::Insert(i)) = f
            && !matches!(i.rev, Rev::Foreign { .. })
        {
            *n.entry(i.part.to_string()).or_default() += 1;
        }
    }
    json!(n)
}

/// An object's JSON text with `extra`, a member already written as text,
/// in its sorted place: the bytes the object would give holding it.
fn object_text(v: &Value, extra: Option<(&str, &str)>) -> String {
    let Some((key, raw)) = extra else {
        return v.to_string();
    };
    let mut text = String::from("{");
    let mut extra = Some(raw);
    let mut first = true;
    let mut member = |text: &mut String, k: &str, raw: &str| {
        if !std::mem::take(&mut first) {
            text.push(',');
        }
        text.push_str(&json!(k).to_string());
        text.push(':');
        text.push_str(raw);
    };
    for (k, value) in v.as_object().into_iter().flatten() {
        if k.as_str() > key
            && let Some(raw) = extra.take()
        {
            member(&mut text, key, raw);
        }
        if k != key {
            member(&mut text, k, &value.to_string());
        }
    }
    if let Some(raw) = extra {
        member(&mut text, key, raw);
    }
    text.push('}');
    text
}

/// A rebuild's report, `{commit?, parts, placed?, warnings?}`, written as
/// JSON text part by part: a whole project's (89 MB for the 10,000-part
/// benchmark) held as a `Value` tree took about 18 times that in the
/// daemon (#533). The text is the bytes the `Value` would give. A report
/// with failures is `rebuild_failed`, the report its details.
pub(crate) fn rebuild(
    session: &mut Session,
    part: Option<&str>,
    commit: Option<&str>,
) -> Result<Answer> {
    let ids: Vec<Id> = match part {
        Some(p) => vec![part_id(p)?],
        None => session.project().parts.keys().cloned().collect(),
    };
    // A part it places whose list can't be read refuses it, as it does the
    // whole project's (#2278).
    if part.is_some() {
        for id in crate::assembly::placed_unread(session.project(), &ids[0]) {
            order(session.project().part(&id)?)?;
        }
    }
    // Members in their sorted order, as a `Value`'s map writes them.
    let mut text = String::from("{");
    if let Some(c) = commit {
        text.push_str(r#""commit":"#);
        text.push_str(&json!(c).to_string());
        text.push(',');
    }
    text.push_str(r#""parts":["#);
    let mut warnings = Vec::new();
    let mut failed = 0;
    let job = session.job().clone();
    // Its lengths in the project's unit too (#1637): `answer_live` sees
    // only the text, so the report's parts get theirs here. An
    // occurrence's text holds a pose alone, which keeps none.
    let unit = session.project().manifest.default_unit;
    let stage = job.begin(Phase::Rebuild, "parts", ids.len());
    for (i, id) in ids.into_iter().enumerate() {
        stage.step(|| id.to_string())?;
        // A part whose list can't be read can't be rebuilt.
        order(session.project().part(&id)?)?;
        let (mut report, occurrences) = part_report(session, &id, true)?;
        failed += report["failed"].as_u64().unwrap_or(0) as usize;
        if let Some(Value::Array(w)) = report.as_object_mut().and_then(|o| o.remove("warnings")) {
            warnings.extend(w);
        }
        crate::measure::with_units(&mut report, unit, &[]);
        if i > 0 {
            text.push(',');
        }
        let occurrences = occurrences.as_deref().map(|o| ("occurrences", o));
        text.push_str(&object_text(&report, occurrences));
    }
    text.push(']');
    // The first placed part's failure, for the message: people read that
    // before the details.
    let mut first = None;
    // One assembly's rebuild takes in what fails in every part and assembly
    // it places, at any depth (#158, #2294), as `placed`: each one that
    // fails, once, with its failing features. The whole project's lists
    // them already.
    if let Some(top) = part {
        let ids = crate::assembly::placed_parts(session.project(), &part_id(top)?);
        let mut placed = Vec::new();
        for (id, failing) in session.failing_of(&ids)? {
            let p = session.project().part(&id)?;
            let features: Vec<Value> = failing
                .iter()
                .map(|(fid, e)| {
                    let f = p.features.get(fid).and_then(|f| f.as_ref().ok());
                    json!({"id": fid, "type": f.map(Feature::type_name), "ok": false, "error": e})
                })
                .collect();
            failed += features.len();
            if first.is_none() {
                first = failing.first().map(|(fid, _)| format!("{id}/{fid}"));
            }
            placed.push(json!({"part": id, "revision": p.revision,
                               "failed": features.len(), "features": features}));
        }
        if !placed.is_empty() {
            let mut placed = json!(placed);
            crate::measure::with_units(&mut placed, unit, &[]);
            text.push_str(r#","placed":"#);
            text.push_str(&placed.to_string());
        }
    }
    if !warnings.is_empty() {
        let mut warnings = json!(warnings);
        crate::measure::with_units(&mut warnings, unit, &[]);
        text.push_str(r#","warnings":"#);
        text.push_str(&warnings.to_string());
    }
    text.push('}');
    if failed > 0 {
        let mut message = format!("{failed} feature(s) failed to rebuild");
        if let Some(first) = first {
            message += &format!(": {first} in a part it places");
            if failed > 1 {
                message += &format!(", and {} more", failed - 1);
            }
        }
        // Every feature's status still reaches the agent, in the details.
        return Ok(Answer::raw(Raw::Error {
            code: Code::RebuildFailed,
            message,
            details: text,
        }));
    }
    Ok(Answer::raw(Raw::Result(text)))
}

pub(crate) fn check_format(session: &Session) -> Result<Value> {
    let p = session.project();
    let root = &p.root;
    let rel = |path: &Path| crate::doc::project::relative(root, path);
    let mut non_canonical = Vec::new();
    let mut errors = Vec::new();
    let mut orphans = Vec::new();
    let mut check = |path: &Path| {
        if let Ok(text) = fs::read_to_string(path)
            && crate::doc::canonical::parse(&text).is_ok()
            && !crate::doc::canonical::is_canonical(&text)
        {
            non_canonical.push(rel(path));
        }
    };
    check(&root.join(MANIFEST));
    check(&root.join(crate::doc::project::PDM_CONFIG));
    for part in p.parts.values() {
        check(&part_path(root, &part.id));
        check(&crate::doc::project::properties_path(root, &part.id));
        if let Err(e) = &part.file {
            errors.push(json!(e));
        }
        match &part.parameters {
            Some(Ok(_)) => check(&parameters_path(root, &part.id)),
            Some(Err(e)) => errors.push(json!(e)),
            None => {}
        }
        for (fid, f) in &part.features {
            check(&feature_path(root, &part.id, fid));
            if let Err(e) = f {
                errors.push(json!(e));
            }
        }
        orphans.extend(
            part.orphans()
                .into_iter()
                .map(|f| rel(&feature_path(root, &part.id, f))),
        );
    }
    let clean =
        non_canonical.is_empty() && errors.is_empty() && orphans.is_empty() && p.unknown.is_empty();
    Ok(
        json!({"clean": clean, "non_canonical": non_canonical, "errors": errors,
              "orphans": orphans, "unknown": p.unknown}),
    )
}
