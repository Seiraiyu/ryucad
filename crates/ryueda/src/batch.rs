//! `batch` (ryueda 15.B, design 1366 phase 4): many writes as one
//! checked, logged, undoable change. Its ops run in order in the dry
//! session every write is staged in (15.A), each seeing what the ones
//! before it wrote; the first refusal stops the batch and nothing is
//! written. The end state is judged once (`server::answer`'s guard),
//! written once (`write::keep`) and logged as one entry.

use crate::error::{Code, Error, Result};
use crate::project::Project;
use crate::proto::{BatchOp, Call};
use serde_json::Value;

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
