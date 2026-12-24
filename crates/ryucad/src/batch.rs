//! `batch` (design 603, plan 31.B): many model edits as one checked,
//! logged, undoable change. The ops run in order in a capture session
//! over the working files, as `annotation.propose` runs one, each seeing
//! what the ones before it wrote; the first refusal stops the batch and
//! nothing is written. Then the files that differ are written in one pass
//! (content, the parts' lists, the root files, deletions), and each part
//! the batch changed is rebuilt once, with the assemblies over it.

use crate::doc::id::Id;
use crate::error::{Code, Error, Result};
use crate::live::Live;
use crate::proto::{BatchOp, Request};
use crate::session::Session;
use ryu_session::activity::{Bytes, Files};
use serde_json::Value;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

/// What `batch` is given.
pub struct Ask {
    pub ops: Vec<BatchOp>,
    pub expect: Option<String>,
    pub dry_run: bool,
    pub rebuild: bool,
    /// Delete every part no `part.ensure` or `part.create` op named.
    pub prune: bool,
}

/// `batch`.
pub fn run(
    session: &mut Session,
    mut live: Option<&mut Live>,
    me: Option<&str>,
    ask: Ask,
) -> Result<Value> {
    let requests = requests(&ask.ops)?;
    session.check_project_revision(ask.expect.as_deref())?;
    let working = session.snapshot();
    let mut capture = session.capturing(working.clone())?;
    // Each assembly is solved once, at the end (plan 31.C).
    capture.defer_solves();
    let mut answers = Vec::with_capacity(requests.len());
    let mut named = BTreeSet::new();
    // What `prune` keeps: the parts the ensures and creates name.
    let mut kept: BTreeSet<Id> = BTreeSet::new();
    for (i, (op, req)) in ask.ops.iter().zip(requests).enumerate() {
        // A cancel stops a batch between its ops (and inside one, through
        // the job the capture shares), before anything is written.
        session.job().check().map_err(|e| at_op(e, i, &op.method))?;
        if let Some(p) = op
            .params
            .as_ref()
            .and_then(|p| p.get("part"))
            .and_then(Value::as_str)
        {
            named.insert(p.to_owned());
            if matches!(op.method.as_str(), "part.ensure" | "part.create")
                && let Ok(id) = crate::part::part_id(p)
            {
                kept.insert(id);
            }
        }
        let result = crate::server::dispatch(&mut capture, live.as_deref_mut(), me, req)
            .map_err(|e| at_op(e, i, &op.method))?;
        capture.stamp_no_effect(i);
        answers.push(json!({"method": op.method, "result": result}));
    }
    if ask.prune {
        prune(&mut capture, live, me, &kept)?;
    }
    let judge = capture.take_no_effect();
    let (assemblies, warnings) = solve_deferred(session, &mut capture)?;
    refuse_no_effect(session, &mut capture, &judge, &ask.ops)?;
    session.job().check()?;
    let writes = changed(&working, capture.captured());
    let parts = statuses(&named, &working, &writes);
    let written = writes.len();
    let (revision, parts_now) = if ask.dry_run {
        (capture.project_revision()?, parts_json(&capture, &parts))
    } else {
        if !writes.is_empty() {
            write(session, ordered(writes))?;
        }
        (session.project_revision()?, parts_json(session, &parts))
    };
    let mut answer = json!({"ops": answers, "parts": parts_now, "written": written,
                            "revision": revision});
    if !assemblies.is_empty() {
        answer["assemblies"] = json!(assemblies);
    }
    if !warnings.is_empty() {
        answer["warnings"] = json!(warnings);
    }
    if ask.dry_run {
        answer["dry_run"] = json!(true);
    } else if ask.rebuild {
        let rebuilt = rebuild(session, &parts);
        // What failed, said where an agent looks, beside the mates'
        // (#1786 item 7): the batch is still written, and `ok`.
        let failed = failed_warnings(&rebuilt);
        if !failed.is_empty() {
            let mut all = match answer.get_mut("warnings").map(Value::take) {
                Some(Value::Array(w)) => w,
                _ => Vec::new(),
            };
            all.extend(failed);
            answer["warnings"] = json!(all);
        }
        answer["rebuild"] = rebuilt;
    }
    Ok(answer)
}

/// `prune`: deletes in the capture, through `part.delete` and its
/// checks, every part not `kept`, one no other part places or inserts at
/// working first. When none left can go, the first one's own refusal
/// (`has_dependents`) refuses the batch.
fn prune(
    capture: &mut Session,
    mut live: Option<&mut Live>,
    me: Option<&str>,
    kept: &BTreeSet<Id>,
) -> Result<()> {
    loop {
        let doomed: Vec<Id> = capture
            .project()
            .parts
            .keys()
            .filter(|p| !kept.contains(*p))
            .cloned()
            .collect();
        let Some(first) = doomed.first() else {
            return Ok(());
        };
        let next = doomed
            .iter()
            .find(|p| !placed_by_another(capture.project(), p))
            .unwrap_or(first)
            .clone();
        crate::server::dispatch(
            capture,
            live.as_deref_mut(),
            me,
            Request::PartDelete {
                part: next.to_string(),
                expected_revision: None,
            },
        )
        .map_err(|e| e.with("prune", true).with("pointer", "/prune"))?;
    }
}

/// Whether another part places `part` as an instance or inserts it, at
/// working: what `part.delete` refuses.
fn placed_by_another(project: &crate::doc::project::Project, part: &Id) -> bool {
    use crate::doc::assembly::Rev;
    use crate::doc::files::Feature;
    project
        .parts
        .iter()
        .filter(|(id, _)| *id != part)
        .any(|(_, p)| {
            p.features.values().any(|f| match f {
                Ok(Feature::Instance(i)) => i.part == *part && i.rev == Rev::Working,
                Ok(Feature::Insert(i)) => i.part == *part && i.rev == Rev::Working,
                _ => false,
            })
        })
}

/// Refuses the batch, at the op that wrote it, for the first feature
/// the ops wrote that changes nothing as the batch leaves its part
/// (#1944, design 1685), as `feature.add` and `feature.edit` refuse it
/// alone. A feature that was there before the batch and changed nothing
/// then (or failed) is let be, as an edit of it is alone; one a later op
/// deleted is gone. An op's `allow_no_effect` never noted its feature.
fn refuse_no_effect(
    working: &mut Session,
    capture: &mut Session,
    judge: &[crate::mate::Judge],
    ops: &[BatchOp],
) -> Result<()> {
    let mut seen = BTreeSet::new();
    for j in judge {
        if !seen.insert((&j.part, &j.feature)) {
            continue;
        }
        let Ok(p) = capture.project().part(&j.part) else {
            continue;
        };
        let Some(Ok(f)) = p.features.get(&j.feature) else {
            continue;
        };
        let f = f.clone();
        let existed = working
            .project()
            .part(&j.part)
            .is_ok_and(|p| p.features.contains_key(&j.feature));
        if existed && !crate::server::feature::has_effect(working, &j.part, &j.feature) {
            continue;
        }
        let Ok(r) = capture.rebuilt(&j.part) else {
            continue;
        };
        if let Some(e) = crate::server::feature::no_effect_error(&j.part, &j.feature, &f, r) {
            let method = ops.get(j.op).map_or("", |o| o.method.as_str());
            return Err(at_op(e, j.op, method));
        }
    }
    Ok(())
}

/// The solves the ops deferred (plan 31.C), each assembly once: every
/// assembly the written parts reach whose poses held in the working files
/// (converged, not stale), or that the batch made, is solved as the files
/// now are and its poses written in the capture, as `mate::keep_current`
/// writes them after a single write. An assembly the batch wrote
/// instances or mates to, whose mates held and now can't, refuses the
/// batch, as `mate::refuse_overconstrained` refuses that write alone.
/// Answers the solves' reports and the failing mates' warnings.
fn solve_deferred(
    working: &mut Session,
    capture: &mut Session,
) -> Result<(Vec<Value>, Vec<Value>)> {
    let Some(d) = capture.take_deferred() else {
        return Ok((Vec::new(), Vec::new()));
    };
    let mut reached: Vec<Id> = Vec::new();
    let mut seen = BTreeSet::new();
    for p in d.parts.iter().chain(&d.assembled) {
        if !capture.project().parts.contains_key(p) {
            continue;
        }
        for a in crate::mate::reached(capture.project(), p) {
            if seen.insert(a.clone()) {
                reached.push(a);
            }
        }
    }
    let held_before = |w: &mut Session, a: &Id, stale_too: bool| -> Result<bool> {
        if !w.project().parts.contains_key(a) {
            return Ok(true); // made by the batch
        }
        Ok(w.rebuilt(a)?
            .solve
            .as_ref()
            .is_none_or(|s| s.report.converged && (stale_too || !s.stale())))
    };
    for a in &d.assembled {
        if !capture.project().parts.contains_key(a) || !held_before(working, a, true)? {
            continue;
        }
        if let Some(e) = crate::mate::overconstrained(a, capture.rebuilt(a)?) {
            return Err(e);
        }
    }
    let mut held = Vec::new();
    for a in &reached {
        if held_before(working, a, false)? {
            held.push(a.clone());
        }
    }
    let solved = crate::mate::keep_current(capture, &held)?;
    let warnings = crate::mate::failing_warnings(capture, &reached, "");
    Ok((solved, warnings))
}

/// The requests a batch may hold: the model edits a person may propose
/// (`annotation::PROPOSABLE`), and making and deleting parts. Undo,
/// releases, PDM settings, dependencies, imports, branch switches,
/// doctor's repairs, merge resolutions and another batch can't be.
pub const BATCHABLE: [&str; 28] = [
    "part.create",
    "part.delete",
    "part.ensure",
    "feature.add",
    "feature.edit",
    "feature.delete",
    "feature.move",
    "sketch.edit",
    "param.set",
    "param.delete",
    "param.rename",
    "assembly.move",
    "appearance.set",
    "appearance.clear",
    "materials.set",
    "materials.delete",
    "props.set",
    "bom.renumber",
    "view.save",
    "explode.save",
    "explode.delete",
    "motion.save",
    "motion.delete",
    "drawing.create",
    "drawing.edit",
    "drawing.delete",
    "drawing.rename",
    "drawing.layout",
];

/// The batch's ops as requests, before any runs: `invalid_param` at
/// `/ops/<i>/method` for one that isn't [`BATCHABLE`], and an op's own
/// refusal (with [`at_op`]'s details) for params that don't parse.
pub fn requests(ops: &[BatchOp]) -> Result<Vec<Request>> {
    ops.iter()
        .enumerate()
        .map(|(i, op)| {
            if !BATCHABLE.contains(&op.method.as_str()) {
                return Err(Error::new(
                    Code::InvalidParam,
                    format!(
                        "op {i}: {:?} can't be batched: only model edits and part.create, part.delete and part.ensure can (batch::BATCHABLE)",
                        op.method
                    ),
                )
                .with("op", i)
                .with("method", &op.method)
                .with("pointer", format!("/ops/{i}/method")));
            }
            Request::from_rpc(&op.method, op.params.clone()).map_err(|e| at_op(e, i, &op.method))
        })
        .collect()
}

/// `e`, op `i`'s refusal, saying which op it was: `op` and `method` in
/// its details, and a `pointer` into the op's params made one into the
/// batch's (`/ops/<i>/params…`). A pointer into a file, beside its
/// `path`, is left alone.
pub(crate) fn at_op(e: Error, i: usize, method: &str) -> Error {
    let pointer = match (
        e.details.get("pointer").and_then(Value::as_str),
        e.details.get("path"),
    ) {
        (Some(p), None) => Some(format!("/ops/{i}/params{p}")),
        _ => None,
    };
    let e = e.with("op", i).with("method", method);
    match pointer {
        Some(p) => e.with("pointer", p),
        None => e,
    }
}

/// What the capture wrote that differs from the working files: each
/// path's new bytes, or `None` for a deletion. A file written again as
/// it was, or made and deleted again, isn't a change.
fn changed(
    working: &Files,
    captured: BTreeMap<String, Option<Bytes>>,
) -> BTreeMap<String, Option<Bytes>> {
    captured
        .into_iter()
        .filter(|(p, b)| working.get(p).map(|w| &**w) != b.as_deref())
        .collect()
}

/// Where a write goes in the pass: undo's order (`activity::Project::
/// is_index`) reversed. Content files, then the parts' lists, then the
/// root files; then deletions, the files that list others last.
fn rank(path: &str, bytes: Option<&Bytes>) -> u8 {
    let list = path.ends_with("/part.json");
    let root = !path.contains('/');
    match (bytes.is_some(), list, root) {
        (true, false, false) => 0,
        (true, true, _) => 1,
        (true, false, true) => 2,
        (false, false, false) => 3,
        (false, true, _) => 4,
        (false, false, true) => 5,
    }
}

/// `writes` in the order the pass writes them: by [`rank`], then by
/// path. A crash part way leaves complete files: at worst feature files
/// no list names yet, or a list naming the old set, which `doctor`
/// reports and running the batch again finishes.
pub(crate) fn ordered(writes: BTreeMap<String, Option<Bytes>>) -> Vec<(String, Option<Bytes>)> {
    let mut v: Vec<(String, Option<Bytes>)> = writes.into_iter().collect();
    v.sort_by_key(|(p, b)| rank(p, b.as_ref()));
    v
}

/// Writes `writes` in order, each file atomically, through the session;
/// then takes them in, and the lock of what they place from other
/// projects. A write that fails leaves the ones before it, which the
/// activity log keeps, so `undo` takes them back.
fn write(session: &mut Session, writes: Vec<(String, Option<Bytes>)>) -> Result<()> {
    // A cancel no longer counts once the files begin to change.
    session.job().writing();
    // Whatever fails from here, the session takes in what is on disk, so
    // the activity log sees the files that did change and `undo` takes
    // them back; the first error is the answer.
    let done = put(session, &writes);
    let reloaded = session.reload();
    done?;
    reloaded?;
    // What the working files place from other projects may have moved.
    match crate::deps::keep_lock(session) {
        Ok(false) => Ok(()),
        Ok(true) => session.reload(),
        Err(e) => {
            let _ = session.reload();
            Err(e)
        }
    }
}

/// Writes and removes each file in order, then removes the folders of
/// the deleted parts, stopping at the first failure.
fn put(session: &mut Session, writes: &[(String, Option<Bytes>)]) -> Result<()> {
    let root = session.root().to_path_buf();
    let path = |rel: &str| rel.split('/').fold(root.clone(), |p, s| p.join(s));
    for (rel, bytes) in writes {
        match bytes {
            Some(b) => session.write_bytes(&path(rel), b)?,
            None => session.remove_file(&path(rel))?,
        }
    }
    // A deleted part's folder goes with what else lies in it, as
    // `part.delete` alone removes it.
    for (rel, bytes) in writes {
        if let (None, Some(part)) = (bytes, rel.strip_suffix("/part.json"))
            && part.starts_with("parts/")
        {
            let dir = path(part);
            let removed = if dir.exists() {
                // no session: what the files leave on disk (empty folders, stray files) goes too
                std::fs::remove_dir_all(&dir).map_err(|e| Error::io(&dir, &e))
            } else {
                Ok(())
            };
            crate::doc::source::note_written(&dir);
            removed?;
        }
    }
    Ok(())
}

/// Each part the ops named or the batch changed, and what became of it,
/// judged from the bytes: `created` (its list is new), `deleted` (its
/// list went), `updated` (any other file of it changed), else
/// `unchanged`. An op that writes the same bytes again changes nothing.
fn statuses(
    named: &BTreeSet<String>,
    working: &Files,
    writes: &BTreeMap<String, Option<Bytes>>,
) -> BTreeMap<String, &'static str> {
    let mut out: BTreeMap<String, &'static str> =
        named.iter().map(|p| (p.clone(), "unchanged")).collect();
    for (path, bytes) in writes {
        let Some(part) = path
            .strip_prefix("parts/")
            .and_then(|r| r.split('/').next())
        else {
            continue;
        };
        let list = path.ends_with("/part.json");
        let status = match (list, working.contains_key(path), bytes.is_some()) {
            (true, false, true) => "created",
            (true, true, false) => "deleted",
            _ => "updated",
        };
        let e = out.entry(part.to_owned()).or_insert("unchanged");
        if *e == "unchanged" || status != "updated" {
            *e = status;
        }
    }
    out
}

/// `parts` as the answer gives them: each one's status and its revision
/// as `s` has it now (null once deleted).
fn parts_json(s: &Session, parts: &BTreeMap<String, &'static str>) -> Value {
    let map: serde_json::Map<String, Value> = parts
        .iter()
        .map(|(p, status)| {
            let revision = crate::part::part_id(p)
                .ok()
                .and_then(|id| s.project().parts.get(&id))
                .map(|x| x.revision.clone());
            (p.clone(), json!({"status": status, "revision": revision}))
        })
        .collect();
    Value::Object(map)
}

/// Rebuilds each part the batch created or updated, then each assembly
/// that places it at working, each once: every one's report as `rebuild`
/// gives it, and how many features failed. A part that fails to build is
/// reported, never a refusal: the batch is written.
fn rebuild(session: &mut Session, parts: &BTreeMap<String, &'static str>) -> Value {
    let mut ids: Vec<Id> = Vec::new();
    let mut seen: BTreeSet<Id> = BTreeSet::new();
    for (p, status) in parts {
        if !matches!(*status, "created" | "updated") {
            continue;
        }
        let Ok(id) = crate::part::part_id(p) else {
            continue;
        };
        if !session.project().parts.contains_key(&id) {
            continue;
        }
        let over = crate::mate::reached(session.project(), &id);
        for a in std::iter::once(id).chain(over) {
            if seen.insert(a.clone()) {
                ids.push(a);
            }
        }
    }
    let mut reports = Vec::with_capacity(ids.len());
    let mut failed = 0;
    for id in &ids {
        match crate::part::part_report(session, id, false) {
            Ok((report, _)) => {
                failed += report["failed"].as_u64().unwrap_or(0);
                reports.push(report);
            }
            Err(e) => {
                failed += 1;
                reports.push(json!({"part": id, "error": e}));
            }
        }
    }
    json!({"parts": reports, "failed": failed})
}

/// A warning for each feature that failed in `rebuilt`, [`rebuild`]'s
/// answer, and each part that failed whole: its part, its feature, its
/// error and a message, in the reports' order.
fn failed_warnings(rebuilt: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    for report in rebuilt["parts"].as_array().into_iter().flatten() {
        let part = &report["part"];
        let name = part.as_str().unwrap_or_default();
        if let Some(e) = report.get("error") {
            out.push(json!({
                "code": "part_failed",
                "part": part,
                "error": e,
                "message": format!(
                    "part {name} failed in the batch's rebuild: {} (the batch is written)",
                    e["message"].as_str().unwrap_or_default()
                ),
            }));
            continue;
        }
        for f in report["features"].as_array().into_iter().flatten() {
            if f["ok"] != false {
                continue;
            }
            let e = &f["error"];
            out.push(json!({
                "code": "feature_failed",
                "part": part,
                "feature": f["id"],
                "error": e,
                "message": format!(
                    "part {name}: feature {} failed in the batch's rebuild: {} (the batch \
                     is written)",
                    f["id"].as_str().unwrap_or_default(),
                    e["message"].as_str().unwrap_or_default()
                ),
            }));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annotation::propose::PROPOSABLE;
    use crate::annotation::propose::tests::{on_disk, proposable_requests, twin};
    use crate::proto::BatchOp;
    use crate::testing::{call, call_live};
    use ryu_session::job::Job;
    use serde_json::json;
    use std::collections::BTreeSet;

    /// What a project's files changed from `before` to `after`: each
    /// path's new bytes, or `None` for a deletion.
    fn change(
        before: &BTreeMap<String, Vec<u8>>,
        after: &BTreeMap<String, Vec<u8>>,
    ) -> BTreeMap<String, Option<Vec<u8>>> {
        before
            .keys()
            .chain(after.keys())
            .filter(|k| before.get(*k) != after.get(*k))
            .map(|k| (k.clone(), after.get(k).cloned()))
            .collect()
    }

    /// Asserts two twins changed the same (each twin has its own project
    /// ID), naming the files that differ.
    fn same(
        a: BTreeMap<String, Option<Vec<u8>>>,
        b: BTreeMap<String, Option<Vec<u8>>>,
        what: &str,
    ) {
        let text = |v: Option<&Option<Vec<u8>>>| match v {
            None => "(unchanged)".to_owned(),
            Some(None) => "(deleted)".to_owned(),
            Some(Some(v)) => String::from_utf8_lossy(v).into_owned(),
        };
        let paths: BTreeSet<&String> = a.keys().chain(b.keys()).collect();
        let diff: Vec<String> = paths
            .into_iter()
            .filter(|p| a.get(*p) != b.get(*p))
            .map(|p| {
                format!(
                    "{p}:\n  batch: {}\n  alone: {}",
                    text(a.get(p)),
                    text(b.get(p))
                )
            })
            .collect();
        assert!(diff.is_empty(), "{what}: {}", diff.join("\n"));
    }

    fn op(method: &str, params: Value) -> BatchOp {
        BatchOp {
            method: method.into(),
            params: Some(params),
        }
    }

    #[test]
    fn the_batchable_requests_are_the_model_edits_and_parts() {
        let want: BTreeSet<&str> = PROPOSABLE
            .iter()
            .copied()
            .chain(["part.create", "part.delete", "part.ensure"])
            .collect();
        assert_eq!(BATCHABLE.iter().copied().collect::<BTreeSet<_>>(), want);
        assert_eq!(BATCHABLE.len(), want.len(), "no method twice");
    }

    #[test]
    fn an_unbatchable_op_is_refused_before_anything_runs() {
        for method in [
            "undo",
            "batch",
            "release.propose",
            "import",
            "merge.resolve",
        ] {
            let e = requests(&[
                op("part.create", json!({"part": "p"})),
                BatchOp {
                    method: method.into(),
                    params: None,
                },
            ])
            .unwrap_err();
            assert_eq!(e.code, Code::InvalidParam, "{method}");
            assert_eq!(e.details["op"], 1);
            assert_eq!(e.details["method"], method);
            assert_eq!(e.details["pointer"], "/ops/1/method");
        }
    }

    #[test]
    fn an_ops_bad_params_are_its_own_refusal() {
        let e = requests(&[op("part.create", json!({"part": "p", "bogus": 1}))]).unwrap_err();
        assert_eq!(e.code, Code::InvalidDocument);
        assert_eq!(
            (e.details["op"].clone(), e.details["method"].clone()),
            (json!(0), json!("part.create"))
        );
        let ok = requests(&[op("part.create", json!({"part": "p"}))]).unwrap();
        assert_eq!(ok[0].method(), "part.create");
        assert!(requests(&[]).unwrap().is_empty());
    }

    #[test]
    fn a_pointer_into_the_params_becomes_one_into_the_batch() {
        let e = at_op(
            Error::new(Code::InvalidParam, "x").with("pointer", "/parameters/w"),
            3,
            "param.set",
        );
        assert_eq!(e.details["pointer"], "/ops/3/params/parameters/w");
        assert_eq!(e.details["op"], 3);
        let in_file = at_op(
            Error::new(Code::InvalidDocument, "x")
                .with("path", "parts/p/part.json")
                .with("pointer", "/features/0"),
            0,
            "feature.add",
        );
        assert_eq!(in_file.details["pointer"], "/features/0");
        let none = at_op(Error::new(Code::NotFound, "x"), 2, "feature.edit");
        assert!(none.details.get("pointer").is_none());
    }

    #[test]
    fn each_op_sees_what_the_ones_before_it_wrote() {
        let (_dir, mut s) = twin();
        let v = call(
            &mut s,
            "batch",
            json!({"ops": [
                {"method": "feature.add", "params": {"part": "plate", "type": "cylinder", "id": "boss",
                                                     "params": {"radius": 2, "height": 3}}},
                {"method": "feature.edit", "params": {"part": "plate", "id": "boss", "params": {"radius": 4}}},
                {"method": "feature.move", "params": {"part": "plate", "id": "boss", "first": true}}
            ], "dry_run": true}),
        )
        .unwrap();
        let methods: Vec<&str> = v["ops"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| o["method"].as_str().unwrap())
            .collect();
        assert_eq!(methods, ["feature.add", "feature.edit", "feature.move"]);
    }

    #[test]
    fn the_first_refusal_stops_the_batch_and_nothing_is_written() {
        let (dir, mut s) = twin();
        let before = on_disk(dir.path());
        let e = call(
            &mut s,
            "batch",
            json!({"ops": [
                {"method": "feature.edit", "params": {"part": "plate", "id": "slab", "params": {"y": 30}}},
                {"method": "feature.edit", "params": {"part": "plate", "id": "nope", "params": {}}},
                {"method": "materials.set", "params": {"name": "alu", "density": "2.7 g/cm^3"}}
            ]}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::NotFound);
        assert_eq!(e.details["op"], 1);
        assert_eq!(e.details["method"], "feature.edit");
        assert_eq!(on_disk(dir.path()), before);
    }

    /// #1944 (design 1685): a batch judges each feature it wrote at its
    /// end: one that changes nothing then refuses the batch at its op,
    /// nothing written; the op's `allow_no_effect` writes it; a later op
    /// that gives it something to cut lets it be.
    #[test]
    fn no_effect_a_batch_adding_a_hole_that_misses_is_refused_at_its_op() {
        let (dir, mut s) = crate::hole::tests::drilled();
        let before = on_disk(dir.path());
        let hole = |allow: bool| {
            let mut h = json!({"part": "p", "type": "hole", "id": "h", "sketch": "s",
                               "points": ["p5"], "diameter": 2, "depth": {"blind": 3}});
            if allow {
                h["allow_no_effect"] = json!(true);
            }
            json!({"method": "feature.add", "params": h})
        };
        let point = json!({"method": "sketch.edit", "params": {"part": "p", "sketch": "s",
            "ops": [{"op": "add", "id": "p5", "type": "point", "at": [40, 5]}]}});
        let e = call(&mut s, "batch", json!({"ops": [point, hole(false)]})).unwrap_err();
        assert_eq!(
            (
                e.code,
                &e.details["op"],
                &e.details["method"],
                &e.details["feature"]
            ),
            (
                Code::OperationNoEffect,
                &json!(1),
                &json!("feature.add"),
                &json!("h")
            ),
            "{e}"
        );
        assert_eq!(e.details["skipped"][0]["point"], "p5", "{e}");
        assert_eq!(on_disk(dir.path()), before);
        // A dry run is refused the same way.
        let e = call(
            &mut s,
            "batch",
            json!({"ops": [point, hole(false)], "dry_run": true}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::OperationNoEffect, "{e}");
        // The op says so: written.
        call(&mut s, "batch", json!({"ops": [point, hole(true)]})).unwrap();
        assert!(dir.path().join("parts/p/features/h.json").exists());
    }

    #[test]
    fn no_effect_a_later_op_that_gives_it_a_target_is_not_refused() {
        let (dir, mut s) = crate::hole::tests::drilled();
        call(
            &mut s,
            "batch",
            json!({"ops": [
                {"method": "sketch.edit", "params": {"part": "p", "sketch": "s",
                    "ops": [{"op": "add", "id": "p5", "type": "point", "at": [40, 5]}]}},
                {"method": "feature.add", "params": {"part": "p", "type": "hole", "id": "h",
                    "sketch": "s", "points": ["p5"], "diameter": 2, "depth": {"blind": 3}}},
                {"method": "feature.edit", "params": {"part": "p", "id": "b", "params": {"x": 50}}}
            ]}),
        )
        .unwrap();
        assert!(dir.path().join("parts/p/features/h.json").exists());
    }

    #[test]
    fn an_ops_expected_revision_is_checked_against_the_ops_before_it() {
        let (dir, mut s) = twin();
        let before = on_disk(dir.path());
        let plate = crate::part::part_id("plate").unwrap();
        let rev = s.project().part(&plate).unwrap().revision.clone();
        let e = call(
            &mut s,
            "batch",
            json!({"ops": [
                {"method": "feature.edit", "params": {"part": "plate", "id": "slab", "params": {"y": 30}}},
                {"method": "feature.edit", "params": {"part": "plate", "id": "slab", "params": {"z": 6},
                                                      "expected_revision": rev}}
            ]}),
        )
        .unwrap_err();
        assert_eq!(
            (e.code, e.details["op"].clone()),
            (Code::Conflict, json!(1))
        );
        assert_eq!(on_disk(dir.path()), before);
    }

    /// Every batchable request writes in a batch exactly what it writes
    /// alone, as `annotation::propose`'s test checks for proposals.
    #[test]
    fn every_batchable_request_writes_in_a_batch_what_it_writes_alone() {
        let mut asks = proposable_requests();
        asks.push(("part.create", json!({"part": "bolt", "kind": "assembly"})));
        asks.push(("part.delete", json!({"part": "rig"})));
        asks.push((
            "part.ensure",
            json!({"part": "pin", "features": [
                {"id": "shank", "type": "cylinder", "params": {"radius": 3, "height": 10}}]}),
        ));
        let methods: BTreeSet<&str> = asks.iter().map(|(m, _)| *m).collect();
        assert_eq!(methods, BATCHABLE.iter().copied().collect::<BTreeSet<_>>());
        for (method, params) in asks {
            let (a_dir, mut a) = twin();
            let (b_dir, mut b) = twin();
            let (a0, b0) = (on_disk(a_dir.path()), on_disk(b_dir.path()));
            call(
                &mut a,
                "batch",
                json!({"ops": [{"method": method, "params": params.clone()}]}),
            )
            .unwrap_or_else(|e| panic!("{method}: {e:?}"));
            call(&mut b, method, params.clone()).unwrap_or_else(|e| panic!("{method}: {e:?}"));
            same(
                change(&a0, &on_disk(a_dir.path())),
                change(&b0, &on_disk(b_dir.path())),
                method,
            );
        }
    }

    /// Many ops in one batch write what they write one by one.
    #[test]
    fn a_batch_writes_what_its_ops_write_one_by_one() {
        let ops = [
            ("part.create", json!({"part": "bolt"})),
            (
                "param.set",
                json!({"part": "bolt", "parameters": {"r": "3 mm"}}),
            ),
            (
                "feature.add",
                json!({"part": "bolt", "type": "cylinder", "id": "shank",
                                   "params": {"radius": "r", "height": 20}}),
            ),
            (
                "feature.edit",
                json!({"part": "plate", "id": "slab", "params": {"y": 30}}),
            ),
            ("feature.delete", json!({"part": "plate", "id": "extra"})),
            (
                "materials.set",
                json!({"name": "alu", "density": "2.7 g/cm^3"}),
            ),
            (
                "props.set",
                json!({"part": "bolt", "properties": {"name": "Bolt"}}),
            ),
            (
                "feature.add",
                json!({"part": "rig", "type": "instance", "id": "b1", "of": "bolt",
                                   "placement": {"origin": [30, 10, 5]}}),
            ),
            // Made and deleted again: nothing of it is written.
            ("part.create", json!({"part": "tmp"})),
            (
                "feature.add",
                json!({"part": "tmp", "type": "sphere", "id": "s", "params": {"radius": 1}}),
            ),
            ("part.delete", json!({"part": "tmp"})),
        ];
        let (a_dir, mut a) = twin();
        let (b_dir, mut b) = twin();
        let (a0, b0) = (on_disk(a_dir.path()), on_disk(b_dir.path()));
        let all = ops;
        let batch: Vec<Value> = all
            .iter()
            .map(|(m, p)| json!({"method": m, "params": p}))
            .collect();
        call(&mut a, "batch", json!({"ops": batch})).unwrap();
        for (m, p) in &all {
            call(&mut b, m, p.clone()).unwrap_or_else(|e| panic!("{m}: {e:?}"));
        }
        same(
            change(&a0, &on_disk(a_dir.path())),
            change(&b0, &on_disk(b_dir.path())),
            "one by one",
        );
        assert!(
            !a_dir.path().join("parts/tmp").exists(),
            "a part made and deleted leaves no folder"
        );
    }

    #[test]
    fn content_is_written_first_then_lists_then_root_files_then_deletions() {
        let b = |s: &str| -> Option<Bytes> { Some(Bytes::from(s.as_bytes())) };
        let writes: BTreeMap<String, Option<Bytes>> = [
            ("materials.json", b("{}")),
            ("parts/a/features/x.json", None),
            ("parts/a/part.json", b("{}")),
            ("parts/a/features/y.json", b("{}")),
            ("parts/z/part.json", None),
            ("parts/z/features/w.json", None),
            ("parts/b/features/n.json", b("{}")),
            ("ryucad.json", b("{}")),
        ]
        .into_iter()
        .map(|(p, w)| (p.to_owned(), w))
        .collect();
        let order: Vec<String> = ordered(writes).into_iter().map(|(p, _)| p).collect();
        assert_eq!(
            order,
            [
                "parts/a/features/y.json",
                "parts/b/features/n.json",
                "parts/a/part.json",
                "materials.json",
                "ryucad.json",
                "parts/a/features/x.json",
                "parts/z/features/w.json",
                "parts/z/part.json",
            ]
        );
    }

    #[test]
    fn each_part_says_what_became_of_it_from_the_bytes() {
        let (dir, mut s) = twin();
        call(
            &mut s,
            "props.set",
            json!({"part": "pin", "properties": {"name": "Pin"}}),
        )
        .unwrap();
        let ops = json!([
            {"method": "part.create", "params": {"part": "bolt"}},
            {"method": "feature.add", "params": {"part": "bolt", "type": "sphere", "id": "head",
                                                 "params": {"radius": 3}}},
            {"method": "feature.edit", "params": {"part": "plate", "id": "slab", "params": {"y": 30}}},
            {"method": "props.set", "params": {"part": "pin", "properties": {"name": "Pin"}}},
            {"method": "materials.set", "params": {"name": "steel", "density": "7850 kg/m^3"}},
            {"method": "part.delete", "params": {"part": "rig"}}
        ]);
        let before = on_disk(dir.path());
        // Run dry: the same answer, nothing written, no rebuild.
        let dry = call(&mut s, "batch", json!({"ops": ops, "dry_run": true})).unwrap();
        assert_eq!(on_disk(dir.path()), before);
        assert_eq!(dry["dry_run"], true);
        assert!(dry.get("rebuild").is_none());
        let v = call(&mut s, "batch", json!({"ops": ops, "rebuild": false})).unwrap();
        let status = |v: &Value, p: &str| v["parts"][p]["status"].as_str().unwrap().to_owned();
        for v in [&dry, &v] {
            assert_eq!(status(v, "bolt"), "created", "{v}");
            assert_eq!(status(v, "plate"), "updated");
            assert_eq!(status(v, "pin"), "unchanged", "the same properties again");
            assert_eq!(status(v, "rig"), "deleted");
            assert_eq!(v["parts"]["rig"]["revision"], Value::Null);
            assert_eq!(
                v["parts"].as_object().unwrap().len(),
                4,
                "materials name no part"
            );
        }
        assert_eq!(dry["written"], v["written"]);
        let bolt = crate::part::part_id("bolt").unwrap();
        assert_eq!(
            v["parts"]["bolt"]["revision"],
            json!(s.project().part(&bolt).unwrap().revision)
        );
        assert_eq!(v["revision"], json!(s.project_revision().unwrap()));
        assert_eq!(
            on_disk(dir.path())["materials.json"],
            before["materials.json"]
        );
        // The same edit again: unchanged, nothing written.
        let same = call(
            &mut s,
            "batch",
            json!({"ops": [{"method": "feature.edit", "params": {"part": "plate", "id": "slab", "params": {"y": 30}}}]}),
        )
        .unwrap();
        assert_eq!(
            (same["written"].clone(), status(&same, "plate")),
            (json!(0), "unchanged".to_owned())
        );
    }

    #[test]
    fn expect_is_the_project_revision_the_batch_was_written_against() {
        let (dir, mut s) = twin();
        let before = on_disk(dir.path());
        let edit = json!([{"method": "feature.edit",
                           "params": {"part": "plate", "id": "slab", "params": {"y": 30}}}]);
        let e = call(&mut s, "batch", json!({"ops": edit, "expect": "stale"})).unwrap_err();
        assert_eq!(e.code, Code::Conflict);
        assert_eq!(on_disk(dir.path()), before);
        let rev = s.project_revision().unwrap();
        // The project revision is its own settings' (the manifest, PDM,
        // materials, the lock, project parameters): a part's edit leaves it.
        let v = call(&mut s, "batch", json!({"ops": edit, "expect": rev})).unwrap();
        assert_eq!(v["revision"], json!(rev), "a part's edit leaves it");
        let materials = json!([{"method": "materials.set",
                                "params": {"name": "alu", "density": "2.7 g/cm^3"}}]);
        let v = call(&mut s, "batch", json!({"ops": materials, "expect": rev})).unwrap();
        assert_ne!(v["revision"], json!(rev), "the batch moved it");
        assert_eq!(v["revision"], json!(s.project_revision().unwrap()));
        let e = call(&mut s, "batch", json!({"ops": edit, "expect": rev})).unwrap_err();
        assert_eq!(e.code, Code::Conflict, "the old revision is stale now");
    }

    #[test]
    fn a_batch_rebuilds_what_it_changed_and_the_assemblies_over_it_once() {
        let (_dir, mut s) = twin();
        let edit = |r: u32| {
            json!({"ops": [
                {"method": "feature.edit", "params": {"part": "pin", "id": "shank", "params": {"radius": r}}},
                {"method": "feature.edit", "params": {"part": "pin", "id": "shank", "params": {"height": 12}}}
            ]})
        };
        let v = call(&mut s, "batch", edit(3)).unwrap();
        let rebuilt: Vec<&str> = v["rebuild"]["parts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["part"].as_str().unwrap())
            .collect();
        assert_eq!(
            rebuilt,
            ["pin", "rig"],
            "pin once, then the assembly placing it: {v}"
        );
        assert_eq!(v["rebuild"]["failed"], 0);
        // Asked not to, it doesn't.
        let v = call(
            &mut s,
            "batch",
            json!({"ops": edit(4)["ops"], "rebuild": false}),
        )
        .unwrap();
        assert!(v.get("rebuild").is_none());
        // Nothing changed: nothing to rebuild.
        let v = call(&mut s, "batch", edit(4)).unwrap();
        assert_eq!(v["rebuild"]["parts"], json!([]));
    }

    /// A part that fails whole in a batch's rebuild warns once, with its
    /// part, its error and a message, and no feature (#1858 item 3).
    #[test]
    fn a_part_that_fails_whole_warns_part_failed() {
        let rebuilt = json!({"parts": [
            {"part": "plate", "error": {"code": "not_found", "message": "no part plate"}},
        ], "failed": 1});
        let w = failed_warnings(&rebuilt);
        assert_eq!(w.len(), 1, "{w:?}");
        assert_eq!(w[0]["code"], "part_failed");
        assert_eq!(w[0]["part"], "plate");
        assert_eq!(w[0]["error"]["code"], "not_found");
        assert_eq!(
            w[0]["message"],
            "part plate failed in the batch's rebuild: no part plate (the batch is written)"
        );
        assert!(w[0].get("feature").is_none(), "{w:?}");
    }

    #[test]
    fn a_batch_whose_rebuild_fails_is_written_and_warns_of_each_failed_feature() {
        let (_dir, mut s) = twin();
        // A fillet ten times the slab's thickness: written, then refused
        // in the rebuild.
        let v = call(
            &mut s,
            "inspect",
            json!({"part": "plate", "feature": "slab"}),
        )
        .unwrap();
        let edge = format!(
            "plate/slab/{}",
            v["bodies"][0]["edges"][0]["name"].as_str().unwrap()
        );
        let v = call(
            &mut s,
            "batch",
            json!({"ops": [{"method": "feature.add",
                            "params": {"part": "plate", "type": "fillet", "id": "round",
                                       "groups": [{"radius": "50 mm", "edges": [edge]}]}}]}),
        )
        .unwrap();
        assert!(v["written"].as_u64().unwrap() > 0, "{v}");
        let failed = v["rebuild"]["failed"].as_u64().unwrap();
        assert!(failed > 0, "{v}");
        let w: Vec<&Value> = v["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|w| w["code"] == "feature_failed")
            .collect();
        assert_eq!(w.len() as u64, failed, "{v}");
        assert_eq!(w[0]["part"], "plate");
        assert_eq!(w[0]["feature"], "round");
        assert!(w[0]["error"]["code"].is_string(), "{v}");
        assert!(
            w[0]["message"].as_str().unwrap().starts_with(
                "part plate: feature round failed in the batch's rebuild: fillet round: "
            ),
            "{v}"
        );
        // A rebuild that builds says nothing.
        let v = call(
            &mut s,
            "batch",
            json!({"ops": [{"method": "feature.delete",
                            "params": {"part": "plate", "id": "round"}}]}),
        )
        .unwrap();
        assert_eq!(v["rebuild"]["failed"], 0, "{v}");
        assert!(v.get("warnings").is_none(), "{v}");
    }

    #[test]
    fn a_batch_is_one_activity_entry_and_one_undo() {
        let (dir, mut s) = twin();
        let mut live = Live::new();
        let before = on_disk(dir.path());
        call_live(&mut s, &mut live, None, "batch", json!({"ops": [
            {"method": "feature.edit", "params": {"part": "plate", "id": "slab", "params": {"y": 30}}},
            {"method": "part.create", "params": {"part": "bolt"}},
            {"method": "feature.add", "params": {"part": "bolt", "type": "sphere", "id": "head",
                                                 "params": {"radius": 3}}}
        ]}))
        .unwrap();
        let log = |s: &mut Session, live: &mut Live| {
            call_live(s, live, None, "activity.log", json!({})).unwrap()["entries"]
                .as_array()
                .unwrap()
                .clone()
        };
        let e = log(&mut s, &mut live);
        assert_eq!(e.len(), 1, "{e:?}");
        assert_eq!(e[0]["method"], "batch");
        assert_eq!(e[0]["params"]["ops"].as_array().unwrap().len(), 3);
        call_live(&mut s, &mut live, None, "undo", json!({})).unwrap();
        assert_eq!(on_disk(dir.path()), before, "one undo takes the batch back");
        // A batch that changes nothing logs nothing.
        let n = log(&mut s, &mut live).len();
        call_live(
            &mut s,
            &mut live,
            None,
            "batch",
            json!({"ops": [
                {"method": "materials.set", "params": {"name": "steel", "density": "7850 kg/m^3"}}
            ]}),
        )
        .unwrap();
        assert_eq!(log(&mut s, &mut live).len(), n);
    }

    /// A write that fails part way leaves what it wrote, logged, so undo
    /// takes it back (design 603, "Error handling").
    #[cfg(unix)]
    #[test]
    fn a_write_that_fails_part_way_is_logged_and_undone() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, mut s) = twin();
        let mut live = Live::new();
        let before = on_disk(dir.path());
        let locked = dir.path().join("parts/plate/features");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555)).unwrap();
        // Root writes anyway: then there is nothing to test.
        if std::fs::write(locked.join("probe"), b"").is_ok() {
            std::fs::remove_file(locked.join("probe")).unwrap();
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
            eprintln!("skipped: this user writes into a read-only folder");
            return;
        }
        // `pin`'s new file is written first (by path), then `plate`'s fails.
        let e = call_live(&mut s, &mut live, None, "batch", json!({"ops": [
            {"method": "feature.add", "params": {"part": "pin", "type": "sphere", "id": "knob",
                                                 "params": {"radius": 1}}},
            {"method": "feature.add", "params": {"part": "plate", "type": "sphere", "id": "knob",
                                                 "params": {"radius": 1}}}
        ]}))
        .unwrap_err();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(e.code, Code::Io, "{e:?}");
        assert!(dir.path().join("parts/pin/features/knob.json").is_file());
        let log = call_live(&mut s, &mut live, None, "activity.log", json!({})).unwrap();
        assert_eq!(log["entries"][0]["method"], "batch", "{log}");
        call_live(&mut s, &mut live, None, "undo", json!({})).unwrap();
        assert_eq!(on_disk(dir.path()), before);
    }

    /// A deleted part's folder that can't be removed (an empty folder in
    /// a read-only folder of it, which no file deletion names) leaves the
    /// part's files gone, logged, so undo takes them back.
    #[cfg(unix)]
    #[test]
    fn a_part_folder_that_wont_go_is_logged_and_undone() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, mut s) = twin();
        let mut live = Live::new();
        let locked = dir.path().join("parts/rig/stray");
        std::fs::create_dir_all(locked.join("empty")).unwrap();
        let before = on_disk(dir.path());
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555)).unwrap();
        let unlock =
            || std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        // Root removes it anyway: then there is nothing to test.
        if std::fs::write(locked.join("probe"), b"").is_ok() {
            std::fs::remove_file(locked.join("probe")).unwrap();
            unlock();
            eprintln!("skipped: this user writes into a read-only folder");
            return;
        }
        let e = call_live(&mut s, &mut live, None, "batch", json!({"ops": [
            {"method": "feature.edit", "params": {"part": "plate", "id": "slab", "params": {"y": 30}}},
            {"method": "part.delete", "params": {"part": "rig"}}
        ]}))
        .unwrap_err();
        unlock();
        assert_eq!(e.code, Code::Io, "{e:?}");
        assert!(e.message.contains("parts/rig"), "{e:?}");
        assert!(!dir.path().join("parts/rig/part.json").exists());
        assert!(locked.join("empty").is_dir());
        let log = call_live(&mut s, &mut live, None, "activity.log", json!({})).unwrap();
        assert_eq!(log["entries"][0]["method"], "batch", "{log}");
        call_live(&mut s, &mut live, None, "undo", json!({})).unwrap();
        assert_eq!(on_disk(dir.path()), before);
    }

    #[test]
    fn a_deferring_capture_notes_what_it_would_solve_and_solves_nothing() {
        let (_dir, mut s) = crate::mate::tests::hinged();
        let bolt = crate::part::part_id("bolt").unwrap();
        let frame = crate::part::part_id("frame").unwrap();
        let want = crate::mate::current(&mut s, &bolt).unwrap();
        let mut c = s.capturing(s.snapshot()).unwrap();
        assert!(!c.defers_solves());
        c.defer_solves();
        assert!(c.defers_solves());
        assert_eq!(
            crate::mate::current(&mut c, &bolt).unwrap(),
            Vec::<Id>::new()
        );
        let p = c.project().part(&frame).unwrap().clone();
        crate::mate::refuse_overconstrained(&mut c, p).unwrap();
        assert_eq!(
            crate::mate::failing_warnings(&mut c, std::slice::from_ref(&frame), ""),
            Vec::<Value>::new()
        );
        let d = c.take_deferred().unwrap();
        assert_eq!(d.parts.into_iter().collect::<Vec<_>>(), vec![bolt.clone()]);
        assert_eq!(
            d.assembled.into_iter().collect::<Vec<_>>(),
            vec![frame.clone()]
        );
        // Taken, it solves again as it always has.
        assert!(!c.defers_solves());
        assert_eq!(crate::mate::current(&mut c, &bolt).unwrap(), want);
        // A disk session never defers.
        let mut d = s;
        d.defer_solves();
        assert!(!d.defers_solves());
    }

    /// One op that moves a mated assembly writes in a batch what it writes
    /// alone, solved once at the batch's end, and its answer moves the
    /// solve's report to the batch's.
    #[test]
    fn a_batch_solves_its_assemblies_once_at_its_end() {
        // A revolute standing the pin on the plate, its poses written, as
        // mate's `writes_keep_assemblies_current` makes it.
        let current = || {
            let (dir, mut s, a, b) = crate::mate::current_tests::placed();
            call(
                &mut s,
                "feature.add",
                json!({"part": "frame", "type": "mate", "id": "m1", "form": "revolute",
                       "a": a, "b": b, "a_offset": {"origin": ["20 mm", 0, 0]},
                       "b_offset": {"flip": true}}),
            )
            .unwrap();
            (dir, s)
        };
        // The plate's top rises, so the pin standing on it must move.
        let edit = json!({"part": "plate", "id": "slab", "params": {"z": 8}});
        let (a_dir, mut a) = current();
        let (b_dir, mut b) = current();
        let (a0, b0) = (on_disk(a_dir.path()), on_disk(b_dir.path()));
        let v = call(
            &mut a,
            "batch",
            json!({"ops": [{"method": "feature.edit", "params": edit}], "rebuild": false}),
        )
        .unwrap();
        let alone = call(&mut b, "feature.edit", edit.clone()).unwrap();
        same(
            change(&a0, &on_disk(a_dir.path())),
            change(&b0, &on_disk(b_dir.path())),
            "solved",
        );
        assert!(
            alone.get("assemblies").is_some(),
            "the example moves the pin: {alone}"
        );
        assert!(v["ops"][0]["result"].get("assemblies").is_none(), "{v}");
        assert_eq!(v.get("assemblies"), alone.get("assemblies"), "{v}\n{alone}");
    }

    /// An ensure that only drops a part's trailing feature solves the mated
    /// assemblies over it, writing what `feature.delete` writes alone.
    #[test]
    fn an_ensure_that_only_drops_features_solves_the_assemblies_over_it() {
        // The revolute standing the pin on the plate, and a `lift` raising
        // the plate's top 2 mm, the pin solved onto it.
        let current = || {
            let (dir, mut s, a, b) = crate::mate::current_tests::placed();
            call(
                &mut s,
                "feature.add",
                json!({"part": "frame", "type": "mate", "id": "m1", "form": "revolute",
                       "a": a, "b": b, "a_offset": {"origin": ["20 mm", 0, 0]},
                       "b_offset": {"flip": true}}),
            )
            .unwrap();
            let top = crate::mate::tests::face(&mut s, "plate", "slab", [0.0, 0.0, 1.0]);
            call(
                &mut s,
                "feature.add",
                json!({"part": "plate", "type": "move_face", "id": "lift", "direction": "z",
                       "distance": "2 mm", "faces": [format!("plate/slab/{top}")]}),
            )
            .unwrap();
            (dir, s)
        };
        let z = |s: &mut Session| {
            let show = call(s, "feature.show", json!({"part": "frame", "id": "pin"})).unwrap();
            show["pose"]["origin_m"][2].as_f64().unwrap()
        };
        let (a_dir, mut a) = current();
        let (b_dir, mut b) = current();
        assert!((z(&mut a) - 0.007).abs() < 1e-9, "{}", z(&mut a));
        let (a0, b0) = (on_disk(a_dir.path()), on_disk(b_dir.path()));
        let ensure = json!({"method": "part.ensure", "params": {"part": "plate", "features": [
            {"id": "slab", "type": "box", "params": {"x": 100, "y": 50, "z": 5}}]}});
        let v = call(&mut a, "batch", json!({"ops": [ensure], "rebuild": false})).unwrap();
        assert_eq!(v["ops"][0]["result"]["features"]["lift"], "deleted", "{v}");
        assert_eq!(
            v["ops"][0]["result"]["features"]["slab"], "unchanged",
            "{v}"
        );
        let alone = call(
            &mut b,
            "feature.delete",
            json!({"part": "plate", "id": "lift"}),
        )
        .unwrap();
        same(
            change(&a0, &on_disk(a_dir.path())),
            change(&b0, &on_disk(b_dir.path())),
            "dropped",
        );
        assert!(
            alone.get("assemblies").is_some(),
            "the example moves the pin: {alone}"
        );
        assert_eq!(v.get("assemblies"), alone.get("assemblies"), "{v}\n{alone}");
        // The pin is back on the plate's own top, and frame is current.
        assert!((z(&mut a) - 0.005).abs() < 1e-9, "{}", z(&mut a));
        let frame = crate::part::part_id("frame").unwrap();
        assert!(!a.rebuilt(&frame).unwrap().solve.as_ref().unwrap().stale());
    }

    /// An instance or mate write that would leave mates that held unable
    /// to hold refuses the batch at its end, as it refuses alone.
    #[test]
    fn an_overconstraining_batch_is_refused_at_its_end() {
        let (dir, mut s) = crate::mate::tests::hinged();
        let top = crate::mate::tests::face(&mut s, "plate", "slab", [0.0, 0.0, 1.0]);
        let foot = crate::mate::tests::face(&mut s, "bolt", "shank", [0.0, 0.0, -1.0]);
        // Fastened at the plate's origin, against the revolute's 20 × 10 mm.
        let mate = json!({"part": "frame", "type": "mate", "id": "m2", "form": "fastened",
            "a": format!("frame/base/slab/{top}"), "b": format!("frame/pin/shank/{foot}"),
            "b_offset": {"flip": true}});
        let before = on_disk(dir.path());
        let e = call(
            &mut s,
            "batch",
            json!({"ops": [{"method": "feature.add", "params": mate}]}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::AssemblyOverconstrained, "{e:?}");
        assert_eq!(e.details["part"], "frame");
        assert_eq!(on_disk(dir.path()), before);
        // The example is a real conflict: alone it is refused too.
        let e = call(&mut s, "feature.add", mate).unwrap_err();
        assert_eq!(e.code, Code::AssemblyOverconstrained, "{e:?}");
    }

    #[test]
    fn prune_deletes_what_no_ensure_named_unplaced_first() {
        let pin = json!({"method": "part.ensure", "params": {"part": "pin", "features": [
            {"id": "shank", "type": "cylinder", "params": {"radius": 2, "height": 10}}]}});
        // Not asked: nothing else goes.
        let (_dir, mut s) = twin();
        let v = call(&mut s, "batch", json!({"ops": [pin], "rebuild": false})).unwrap();
        assert_eq!(v["parts"].as_object().unwrap().len(), 1, "{v}");
        // Asked: rig first (it places plate), then plate; pin stays.
        let v = call(
            &mut s,
            "batch",
            json!({"ops": [pin], "prune": true, "rebuild": false}),
        )
        .unwrap();
        let st = |p: &str| v["parts"][p]["status"].clone();
        assert_eq!(
            (st("pin"), st("rig"), st("plate")),
            (json!("unchanged"), json!("deleted"), json!("deleted")),
            "{v}"
        );
        assert_eq!(s.project().parts.len(), 1);
        // A kept assembly placing what isn't named: refused, nothing written.
        let (dir, mut s) = twin();
        let before = on_disk(dir.path());
        let rig = json!({"method": "part.ensure", "params": {"part": "rig", "features": [
            {"id": "base", "type": "instance", "of": "plate", "fixed": true},
            {"id": "p1", "type": "instance", "of": "pin", "placement": {"origin": [10, 10, 5]}}]}});
        let e = call(&mut s, "batch", json!({"ops": [rig], "prune": true})).unwrap_err();
        assert_eq!(e.code, Code::HasDependents, "{e:?}");
        assert_eq!(
            (e.details["prune"].clone(), e.details["pointer"].clone()),
            (json!(true), json!("/prune"))
        );
        assert_eq!(on_disk(dir.path()), before);
        // part.create names a part too.
        let (_dir, mut s) = twin();
        let v = call(
            &mut s,
            "batch",
            json!({"ops": [pin, {"method": "part.create", "params": {"part": "new"}}],
                   "prune": true, "rebuild": false}),
        )
        .unwrap();
        assert_eq!(v["parts"]["new"]["status"], "created", "{v}");
        assert_eq!(s.project().parts.len(), 2);
    }

    #[test]
    fn a_cancel_stops_a_batch_between_its_ops_and_writes_nothing() {
        let (dir, mut s) = twin();
        let before = on_disk(dir.path());
        s.set_job(Job::cancelled_at(2));
        let e = call(&mut s, "batch", json!({"ops": [
            {"method": "feature.edit", "params": {"part": "plate", "id": "slab", "params": {"y": 30}}},
            {"method": "feature.edit", "params": {"part": "plate", "id": "slab", "params": {"z": 6}}},
            {"method": "materials.set", "params": {"name": "alu", "density": "2.7 g/cm^3"}}
        ]}))
        .unwrap_err();
        s.set_job(Job::default());
        assert_eq!(e.code, Code::Cancelled);
        assert_eq!(on_disk(dir.path()), before);
    }
}
