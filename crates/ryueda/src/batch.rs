//! `batch` (ryueda 15.B, design 1366 phase 4): many writes as one
//! checked, logged, undoable change. Its ops run in order in the dry
//! session every write is staged in (15.A), each seeing what the ones
//! before it wrote; the first refusal stops the batch and nothing is
//! written. The end state is judged once (`server::answer`'s guard),
//! written once (`write::keep`) and logged as one entry.

use crate::Eda;
use crate::error::{Code, Error, Result};
use crate::project::Project;
use crate::proto::{BatchOp, Call};
use crate::session::Session;
use ryu_session::live::Live;
use serde_json::{Value, json};

/// The writes a batch can't hold: the log's own (`undo`, `redo`),
/// another batch, the imports, the library's dependencies (they read
/// outside the project), doctor's repairs (they answer the disk after
/// writing), and PDM's and releases' publishing.
pub const UNBATCHABLE: [&str; 16] = [
    "undo",
    "redo",
    "batch",
    "import.kicad",
    "import.altium",
    "import.design",
    "import.update",
    "import.forget",
    "lib.add",
    "lib.pin",
    "lib.update",
    "doctor.repair",
    "pdm.init",
    "pdm.new_id",
    "release.propose",
    "release.obsolete",
];

/// Whether `method` may be an op: a write ([`crate::proto::WRITES`]) that
/// isn't [`UNBATCHABLE`].
pub fn batchable(method: &str) -> bool {
    !UNBATCHABLE.contains(&method) && crate::proto::WRITES.contains(&method)
}

/// The batch's ops as calls, before any runs: `invalid_param` at
/// `/ops/<i>/method` for one that isn't [`batchable`], at
/// `/ops/<i>/params/<key>` for an op's own preview, and an op's own
/// refusal (with [`at_op`]'s details) for params that don't parse.
pub fn calls(ops: &[BatchOp]) -> Result<Vec<Call>> {
    ops.iter()
        .enumerate()
        .map(|(i, op)| {
            if !batchable(&op.method) {
                return Err(Error::new(
                    Code::InvalidParam,
                    format!(
                        "op {i}: {:?} can't be batched: only writes can, and not undo, redo, a batch, imports, lib add|pin|update, doctor repair, pdm init|new-id or release propose|obsolete (batch::UNBATCHABLE)",
                        op.method
                    ),
                )
                .with("op", i)
                .with("method", &op.method)
                .with("pointer", format!("/ops/{i}/method")));
            }
            for k in ["dry_run", "brief", "allow_errors"] {
                if op.params.as_ref().and_then(|p| p.get(k)).is_some() {
                    return Err(Error::new(
                        Code::InvalidParam,
                        format!("op {i}: {k} is the batch's, not an op's"),
                    )
                    .with("op", i)
                    .with("method", &op.method)
                    .with("pointer", format!("/ops/{i}/params/{k}")));
                }
            }
            Call::from_rpc(&op.method, op.params.clone()).map_err(|e| at_op(e, i, &op.method))
        })
        .collect()
}

/// `e`, op `i`'s refusal, saying which op it was: `op` and `method` in
/// its details, and a `pointer` into the op's params made one into the
/// batch's (`/ops/<i>/params…`). A pointer into a file, beside its
/// `path`, is left alone (ryucad's `batch::at_op`).
pub fn at_op(e: Error, i: usize, method: &str) -> Error {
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

/// `batch`'s ops, run in order through `server::working` in the dry
/// session `server::answer` staged the batch in: each sees what the ones
/// before it wrote, keeps its own `expect` and file-fault refusal, and
/// its answer loses its `drc` (the batch's end state is judged once, in
/// `answer`). The first refusal, or a cancel between ops, stops the
/// batch; `answer` then puts the session back and nothing is written.
pub fn run(
    session: &mut Session,
    mut live: Option<&mut Live<Eda>>,
    me: Option<&str>,
    ops: &[BatchOp],
    expect: Option<&str>,
    job: &ryu_session::job::Job,
) -> Result<Value> {
    let calls = calls(ops)?;
    crate::server::check_revision("the project", &revision(session.project()), expect)?;
    session.batching = true;
    let mut answers = Vec::with_capacity(calls.len());
    let ran = || -> Result<()> {
        let stage = job.begin(ryu_session::job::Phase::Batch, "ops", ops.len());
        for (i, (op, call)) in ops.iter().zip(calls).enumerate() {
            stage
                .step(|| op.method.clone())
                .map_err(|e| at_op(e, i, &op.method))?;
            // Each op's board, the only one when it names none (ryueda 15.D).
            let mut req = call.req;
            crate::board::cmd::fill(&mut req, session.project())
                .map_err(|e| at_op(e, i, &op.method))?;
            let a = crate::server::working(session, live.as_deref_mut(), me, req, job)
                .map_err(|e| at_op(e, i, &op.method))?;
            let mut result = a.result;
            if let Some(o) = result.as_object_mut() {
                o.remove("drc");
            }
            answers.push(json!({"method": op.method, "result": result}));
        }
        job.check()
    };
    let ran = ran();
    session.batching = false;
    ran?;
    let written: std::collections::BTreeSet<&str> = session
        .dry_writes()
        .iter()
        .map(|(p, _)| p.as_str())
        .collect();
    Ok(json!({"ops": answers, "written": written.len()}))
}

/// What a batch file holds (`ryueda batch FILE`): its ops, and the
/// batch's own `expect` and preview, which the CLI's flags override.
#[derive(Debug, Default, PartialEq)]
pub struct File {
    pub ops: Vec<BatchOp>,
    pub expect: Option<String>,
    pub dry_run: bool,
    pub brief: bool,
    pub allow_errors: bool,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Whole {
    ops: Vec<BatchOp>,
    #[serde(default)]
    expect: Option<String>,
    #[serde(default)]
    dry_run: bool,
    #[serde(default)]
    brief: bool,
    #[serde(default)]
    allow_errors: bool,
}

/// Reads a batch file: an object `{ops, expect?, dry_run?, brief?,
/// allow_errors?}`, a bare array of ops, or JSON lines with one op a
/// line (blank lines skipped). `invalid_document` says what doesn't read,
/// and on which line.
pub fn read(text: &str) -> Result<File> {
    let bad = |m: String| Error::new(Code::InvalidDocument, m);
    let whole = text.trim_start();
    // One JSON value (an object with `ops`, or an array) is the whole file.
    if let Ok(v) = serde_json::from_str::<Value>(whole)
        && (v.is_array() || v.get("ops").is_some())
    {
        if v.is_array() {
            let ops: Vec<BatchOp> =
                serde_json::from_value(v).map_err(|e| bad(format!("batch: {e}")))?;
            return Ok(File {
                ops,
                ..File::default()
            });
        }
        let w: Whole = serde_json::from_value(v).map_err(|e| bad(format!("batch: {e}")))?;
        return Ok(File {
            ops: w.ops,
            expect: w.expect,
            dry_run: w.dry_run,
            brief: w.brief,
            allow_errors: w.allow_errors,
        });
    }
    let mut ops = Vec::new();
    for (n, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let op: BatchOp = serde_json::from_str(line)
            .map_err(|e| bad(format!("batch line {}: {e}", n + 1)).with("line", n + 1))?;
        ops.push(op);
    }
    Ok(File {
        ops,
        ..File::default()
    })
}

/// What a batch's `expect` is checked against, and its answer's
/// `revision`: a hash of every revision `server::revisions` gives
/// (project, blocks, layouts, boards, libraries, standards, style), in
/// key order, so any file an op could write moves it.
pub fn revision(p: &Project) -> String {
    let mut h = blake3::Hasher::new();
    h.update(b"ryueda.batch.1");
    for (k, v) in crate::server::revisions(p) {
        h.update(k.as_bytes());
        h.update(b"\0");
        h.update(v.to_string().as_bytes());
        h.update(b"\n");
    }
    h.finalize().to_hex()[..32].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Code;
    use serde_json::json;

    use ryu_session::job::Job;
    use std::path::Path;

    /// Says where a test is, on stderr: a test that hangs is killed with
    /// its output printed, so the last line names the call it hung in
    /// (#2264, #1778).
    fn at(step: &str) {
        let t = std::thread::current();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        eprintln!("#2264: {now} {}: {step}", t.name().unwrap_or("?"));
    }

    /// A project with block `b` and rail `vin`, and its daemon's state.
    fn project() -> (tempfile::TempDir, Option<Session>, Live<Eda>) {
        at("init");
        let dir = tempfile::tempdir().unwrap();
        crate::server::init(dir.path(), Some(crate::units::Unit::Mm), false).unwrap();
        let mut slot = None;
        let mut live = Live::<Eda>::default();
        for (m, p) in [
            ("block.create", json!({"name": "B", "id": "b"})),
            ("rail.add", json!({"name": "VIN", "id": "vin"})),
        ] {
            call(&mut slot, &mut live, dir.path(), m, p).unwrap();
        }
        (dir, slot, live)
    }

    fn call(
        slot: &mut Option<Session>,
        live: &mut Live<Eda>,
        root: &Path,
        method: &str,
        params: Value,
    ) -> Result<Value> {
        call_job(slot, live, root, method, params, &Job::default())
    }

    fn call_job(
        slot: &mut Option<Session>,
        live: &mut Live<Eda>,
        root: &Path,
        method: &str,
        params: Value,
        job: &Job,
    ) -> Result<Value> {
        let c = Call::from_rpc(method, Some(params))?;
        // Its first call opens the session and starts its file watch.
        let opens = if slot.is_none() { ", opening" } else { "" };
        at(&format!("{method}{opens}"));
        let r = crate::server::handle_call(slot, Some(live), None, root, c, job);
        at(&format!("{method} answered"));
        r.map(|a| a.result)
    }

    /// Every project file and its bytes.
    fn on_disk(root: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
        let mut out = std::collections::BTreeMap::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                    continue;
                }
                let rel = p
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(rel, std::fs::read(&p).unwrap());
            }
        }
        out
    }

    fn entries(s: &mut Option<Session>, live: &mut Live<Eda>, root: &Path) -> Vec<Value> {
        call(s, live, root, "activity.log", json!({})).unwrap()["entries"]
            .as_array()
            .unwrap()
            .clone()
    }

    /// #2662: a batch that panics between two files names both, and the
    /// daemon's `undo` takes the written one back.
    #[test]
    fn a_batch_stopped_partway_names_its_files_and_is_undone() {
        let (_dir, mut s, mut live) = project();
        // As the session names it: Windows may spell a temporary folder
        // two ways (`RUNNER~1`), and the stop below goes by the path.
        let root = s.as_ref().unwrap().root().to_path_buf();
        let before = on_disk(&root);
        let ops = json!({"ops": [
            {"method": "block.create", "params": {"name": "C", "id": "c"}},
            {"method": "block.create", "params": {"name": "D", "id": "d"}},
        ]});
        // The first file it writes, found by a run that is undone.
        call(&mut s, &mut live, &root, "batch", ops.clone()).unwrap();
        let made: Vec<String> = on_disk(&root).into_keys().collect();
        let new = made.iter().find(|p| !before.contains_key(*p)).unwrap();
        call(&mut s, &mut live, &root, "undo", json!({})).unwrap();
        assert_eq!(on_disk(&root), before);
        ryu_doc::testing::panic_after_writing(&new.split('/').fold(root.clone(), |p, s| p.join(s)));
        let e = call(&mut s, &mut live, &root, "batch", ops).unwrap_err();
        assert_eq!(e.code, Code::Internal);
        assert_eq!(e.details["written"], json!([new]));
        let left = e.details["unwritten"].as_array().unwrap();
        assert!(!left.is_empty() && !left.contains(&json!(new)), "{left:?}");
        assert!(e.message.contains("`ryueda undo`"), "{}", e.message);
        assert_ne!(on_disk(&root), before);
        call(&mut s, &mut live, &root, "undo", json!({})).unwrap();
        assert_eq!(on_disk(&root), before);
    }

    #[test]
    fn each_op_sees_what_the_ones_before_it_wrote() {
        let (dir, mut s, mut live) = project();
        let v = call(
            &mut s,
            &mut live,
            dir.path(),
            "batch",
            json!({"ops": [
                {"method": "net.add", "params": {"block": "b", "name": "SDA", "id": "sda"}},
                {"method": "net.edit", "params": {"net": "b/sda", "voltage": "3.3 V"}},
                {"method": "net.add", "params": {"block": "b", "name": "SCL", "id": "scl"}}
            ]}),
        )
        .unwrap();
        assert_eq!(v["ops"].as_array().unwrap().len(), 3, "{v}");
        assert_eq!(v["ops"][0]["method"], "net.add");
        assert!(v["written"].as_u64().unwrap() >= 2, "{v}");
        assert!(
            v["checks"]["erc"].is_array(),
            "a real batch answers its ERC delta: {v}"
        );
        assert_eq!(
            v["revision"],
            json!(revision(s.as_ref().unwrap().project()))
        );
        assert!(dir.path().join("blocks/b/nets/sda.json").is_file());
        assert!(dir.path().join("blocks/b/nets/scl.json").is_file());
    }

    /// #1751's review: a batch's `board.rules.*` and footprint edits take
    /// their "before" through `drc::before`, so each op asks for no board
    /// check of its own: three rules ops ask for as many as one.
    #[test]
    fn batched_rules_ops_skip_their_per_op_check() {
        let checks = |n: usize| {
            let (dir, mut s, mut live) = project();
            for (m, p) in [
                (
                    "design.create",
                    json!({"name": "Main", "root": "b", "id": "main"}),
                ),
                (
                    "board.create",
                    json!({"name": "Main", "design": "main", "rect": ["30 mm", "20 mm"], "id": "main"}),
                ),
            ] {
                call(&mut s, &mut live, dir.path(), m, p).unwrap();
            }
            let ops: Vec<Value> = (0..n)
                .map(|i| {
                    json!({"method": "board.rules.add", "params": {
                        "board": "main", "id": format!("r{i}"), "scope": {"net": "vin"},
                        "priority": i + 1, "set": ["clearance=0.2mm"]
                    }})
                })
                .collect();
            let before = s.as_ref().unwrap().board_checks;
            let v = call(&mut s, &mut live, dir.path(), "batch", json!({"ops": ops})).unwrap();
            assert_eq!(v["ops"].as_array().unwrap().len(), n, "{v}");
            s.as_ref().unwrap().board_checks - before
        };
        let (one, three) = (checks(1), checks(3));
        assert_eq!(
            one, three,
            "each batched rules op asked for a board check of its own"
        );
    }

    #[test]
    fn the_first_refusal_stops_the_batch_and_nothing_is_written() {
        let (dir, mut s, mut live) = project();
        let before = on_disk(dir.path());
        let e = call(
            &mut s,
            &mut live,
            dir.path(),
            "batch",
            json!({"ops": [
                {"method": "net.add", "params": {"block": "b", "name": "SDA", "id": "sda"}},
                {"method": "net.add", "params": {"block": "b", "name": "SDA2", "id": "sda"}}
            ]}),
        )
        .unwrap_err();
        assert_eq!(e.details["op"], 1, "{e:?}");
        assert_eq!(e.details["method"], "net.add");
        assert_eq!(on_disk(dir.path()), before);
        // The session carries on from the files: the first op alone works.
        call(
            &mut s,
            &mut live,
            dir.path(),
            "net.add",
            json!({"block": "b", "name": "SDA", "id": "sda"}),
        )
        .unwrap();
    }

    #[test]
    fn expect_is_the_revision_the_batch_was_written_against() {
        let (dir, mut s, mut live) = project();
        let e = call(
            &mut s,
            &mut live,
            dir.path(),
            "batch",
            json!({"expect": "stale", "ops": [
                {"method": "net.add", "params": {"block": "b", "name": "N"}}
            ]}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::Conflict, "{e:?}");
        let now = revision(s.as_ref().unwrap().project());
        call(
            &mut s,
            &mut live,
            dir.path(),
            "batch",
            json!({"expect": now, "ops": [
                {"method": "net.add", "params": {"block": "b", "name": "N"}}
            ]}),
        )
        .unwrap();
    }

    #[test]
    fn a_dry_batch_answers_and_writes_nothing() {
        let (dir, mut s, mut live) = project();
        let before = on_disk(dir.path());
        let v = call(
            &mut s,
            &mut live,
            dir.path(),
            "batch",
            json!({"dry_run": true, "ops": [
                {"method": "net.add", "params": {"block": "b", "name": "N", "id": "n"}}
            ]}),
        )
        .unwrap();
        assert_eq!(v["dry_run"], true, "{v}");
        assert!(v["revision"].is_string(), "{v}");
        assert_eq!(on_disk(dir.path()), before);
        let log = entries(&mut s, &mut live, dir.path());
        assert!(log.iter().all(|e| e["method"] != "batch"), "{log:?}");
    }

    #[test]
    fn a_batch_is_one_activity_entry_and_one_undo() {
        let (dir, mut s, mut live) = project();
        let before = on_disk(dir.path());
        call(
            &mut s,
            &mut live,
            dir.path(),
            "batch",
            json!({"ops": [
                {"method": "net.add", "params": {"block": "b", "name": "SDA", "id": "sda"}},
                {"method": "net.add", "params": {"block": "b", "name": "SCL", "id": "scl"}},
                {"method": "rail.edit", "params": {"rail": "vin", "name": "VBUS"}}
            ]}),
        )
        .unwrap();
        let log = entries(&mut s, &mut live, dir.path());
        // The log is oldest first.
        let last = log.last().unwrap();
        assert_eq!(last["method"], "batch", "{log:?}");
        assert_eq!(last["files"].as_array().unwrap().len(), 3, "{log:?}");
        call(&mut s, &mut live, dir.path(), "undo", json!({})).unwrap();
        assert_eq!(on_disk(dir.path()), before);
    }

    /// A write that fails part way answers `io` and is still logged, so
    /// undo takes back what it wrote (ryucad 31.B's rule).
    #[cfg(unix)]
    #[test]
    fn a_write_that_fails_part_way_is_logged_and_undone() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, mut s, mut live) = project();
        let before = on_disk(dir.path());
        let rails = dir.path().join("rails");
        std::fs::set_permissions(&rails, std::fs::Permissions::from_mode(0o555)).unwrap();
        if std::fs::write(rails.join("probe"), b"").is_ok() {
            std::fs::remove_file(rails.join("probe")).unwrap();
            std::fs::set_permissions(&rails, std::fs::Permissions::from_mode(0o755)).unwrap();
            eprintln!("skipped: this user writes into a read-only folder");
            return;
        }
        // The net's file is written first (content), then the rail's fails.
        let e = call(
            &mut s,
            &mut live,
            dir.path(),
            "batch",
            json!({"ops": [
                {"method": "net.add", "params": {"block": "b", "name": "SDA", "id": "sda"}},
                {"method": "rail.add", "params": {"name": "3V3", "id": "v3v3"}}
            ]}),
        )
        .unwrap_err();
        std::fs::set_permissions(&rails, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(e.code, Code::Io, "{e:?}");
        assert!(dir.path().join("blocks/b/nets/sda.json").is_file());
        let log = entries(&mut s, &mut live, dir.path());
        assert_eq!(log.last().unwrap()["method"], "batch", "{log:?}");
        call(&mut s, &mut live, dir.path(), "undo", json!({})).unwrap();
        assert_eq!(on_disk(dir.path()), before);
    }

    #[test]
    fn a_batch_that_changes_nothing_records_nothing() {
        let (dir, mut s, mut live) = project();
        let was = entries(&mut s, &mut live, dir.path()).len();
        let v = call(&mut s, &mut live, dir.path(), "batch", json!({"ops": []})).unwrap();
        assert_eq!(v["written"], 0, "{v}");
        assert_eq!(entries(&mut s, &mut live, dir.path()).len(), was);
    }

    #[test]
    fn a_cancel_stops_a_batch_between_its_ops_and_writes_nothing() {
        let (dir, mut s, mut live) = project();
        let before = on_disk(dir.path());
        let e = call_job(
            &mut s,
            &mut live,
            dir.path(),
            "batch",
            json!({"ops": [
                {"method": "net.add", "params": {"block": "b", "name": "A", "id": "a"}},
                {"method": "net.add", "params": {"block": "b", "name": "B", "id": "bb"}}
            ]}),
            &Job::cancelled_at(2),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::Cancelled, "{e:?}");
        assert!(e.details["op"].is_u64(), "{e:?}");
        assert_eq!(on_disk(dir.path()), before);
    }

    #[test]
    fn a_batch_file_is_an_object_an_array_or_json_lines() {
        let one = r#"{"method":"net.add","params":{"block":"b","name":"A"}}"#;
        let obj = format!(r#"{{"ops":[{one}],"expect":"r1","dry_run":true}}"#);
        let r = read(&obj).unwrap();
        assert_eq!(
            (r.ops.len(), r.expect.as_deref(), r.dry_run),
            (1, Some("r1"), true)
        );
        let arr = format!("[{one},{one}]");
        assert_eq!(read(&arr).unwrap().ops.len(), 2);
        let lines = format!("{one}\n\n{one}\n{one}\n");
        assert_eq!(read(&lines).unwrap().ops.len(), 3);
        // One op alone on one line is a line, not a whole file.
        assert_eq!(read(&format!("{one}\n")).unwrap().ops.len(), 1);
        let e = read("{\"method\": 3}\n").unwrap_err();
        assert_eq!(e.code, Code::InvalidDocument, "{e:?}");
        assert_eq!(e.details["line"], 1, "{e:?}");
        // Its details are declared: a debug build's answer would panic.
        assert!(
            ryu_doc::error::details::problems(e.code, &e.details).is_empty(),
            "{e:?}"
        );
    }

    fn op(method: &str, params: Value) -> BatchOp {
        BatchOp {
            method: method.into(),
            params: Some(params),
        }
    }

    #[test]
    fn every_write_but_the_logs_imports_and_publishing_is_batchable() {
        for m in [
            "net.add",
            "rail.add",
            "board.via.add",
            "board.route",
            "comment.add",
            "merge.resolve",
            "footprint.edit",
            "layout.place",
        ] {
            assert!(batchable(m), "{m}");
        }
        for m in UNBATCHABLE {
            assert!(!batchable(m), "{m}");
        }
        // A read is never an op.
        assert!(!batchable("netlist"));
        assert!(!batchable("board.drc"));
    }

    #[test]
    fn an_unbatchable_op_is_refused_before_anything_runs() {
        let e = calls(&[
            op("net.add", json!({"block": "b", "name": "N"})),
            op("undo", json!({})),
        ])
        .unwrap_err();
        assert_eq!(e.code, Code::InvalidParam, "{e:?}");
        assert_eq!(e.details["op"], 1);
        assert_eq!(e.details["method"], "undo");
        assert_eq!(e.details["pointer"], "/ops/1/method");
    }

    #[test]
    fn an_ops_own_preview_is_refused_at_its_key() {
        let e = calls(&[op(
            "net.add",
            json!({"block": "b", "name": "N", "dry_run": true}),
        )])
        .unwrap_err();
        assert_eq!(e.code, Code::InvalidParam, "{e:?}");
        assert_eq!(e.details["pointer"], "/ops/0/params/dry_run");
    }

    #[test]
    fn an_ops_bad_params_are_its_own_refusal_at_the_op() {
        let e = calls(&[op("net.add", json!({"block": 3}))]).unwrap_err();
        assert_eq!(e.code, Code::InvalidDocument, "{e:?}");
        assert_eq!(e.details["op"], 0);
        assert_eq!(e.details["method"], "net.add");
    }

    #[test]
    fn a_pointer_into_the_params_becomes_one_into_the_batch() {
        let e = Error::new(Code::InvalidParam, "x").with("pointer", "/name");
        let e = at_op(e, 2, "net.add");
        assert_eq!(e.details["pointer"], "/ops/2/params/name");
        // A pointer into a file, beside its path, stays the file's.
        let e = Error::new(Code::InvalidDocument, "x")
            .with("path", "rails/a.json")
            .with("pointer", "/name");
        assert_eq!(at_op(e, 0, "rail.add").details["pointer"], "/name");
    }
}
