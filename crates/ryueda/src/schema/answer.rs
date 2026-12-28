//! The answers whose shape is promised (ryueda 15.C, question 1912): every
//! write's envelope, `batch`, and the answers `schema_outputs` versions
//! (`server::versioned`, check's report and the scenes). Every other
//! answer's schema is left out rather than guessed.
//!
//! Each schema is written by hand, as `json!`, since these answers are
//! built as `json!` too; `the_answer_schemas_match_the_answers` (in
//! `tests/git.rs`) runs them against the answers themselves.

use serde_json::{Value, json};

/// What every write adds to its own answer (15.A's `checks`).
fn envelope() -> Value {
    json!({
        "checks": {
            "type": "object",
            "description": "The boards' DRC after the write; ERC only on a dry run.",
            "properties": {"boards": {"type": "array"}, "erc": {"type": "object"}}
        },
        "dry_run": {"const": true, "description": "Present on a dry run: nothing was written."},
        "allowed": {"type": "array", "description": "The DRC errors --allow-errors let through."},
        "warnings": {"type": "array", "items": {"type": "string"}}
    })
}

/// An object schema of `props`, `required` there; a write's (`write`)
/// gains the envelope, and an open one (`open`) leaves its own keys
/// undescribed.
fn object(required: &[&str], mut props: Value, write: bool, open: bool) -> Value {
    if write {
        for (k, v) in envelope().as_object().into_iter().flatten() {
            props[k] = v.clone();
        }
    }
    let mut s = json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "type": "object",
        "required": required,
        "properties": props,
    });
    // A write's own keys aren't described: its schema promises the
    // envelope.
    s["additionalProperties"] = json!(open);
    s
}

const ARRAY: fn() -> Value = || json!({"type": "array"});
const OBJECT: fn() -> Value = || json!({"type": "object"});
const STRING: fn() -> Value = || json!({"type": "string"});
const BOOL: fn() -> Value = || json!({"type": "boolean"});
const COUNT: fn() -> Value = || json!({"type": "integer", "minimum": 0});
const ANY: fn() -> Value = || json!({});

/// A versioned answer's keys, the ones it always has first.
fn versioned(always: &[(&str, Value)], sometimes: &[(&str, Value)]) -> Value {
    let mut props = serde_json::Map::new();
    props.insert(
        "schema".into(),
        json!({"const": crate::OUTPUT_SCHEMA, "description": "OUTPUT_SCHEMA: the answer's shape."}),
    );
    // Read at a revision (`--rev`), an answer names its commit
    // (`server::with_commit`).
    props.insert(
        "commit".into(),
        json!({"type": ["string", "null"], "description": "The commit a --rev read was read at."}),
    );
    for (k, v) in always.iter().chain(sometimes) {
        props.insert((*k).into(), v.clone());
    }
    let mut required = vec!["schema"];
    required.extend(always.iter().map(|(k, _)| *k));
    object(&required, Value::Object(props), false, false)
}

/// The answer schema of `method`, when its shape is promised.
pub fn of(method: &str) -> Option<Value> {
    Some(match method {
        "batch" => object(
            &["ops", "written", "revision", "checks"],
            json!({
                "ops": {"type": "array", "description": "Each op's own answer, in order."},
                "written": {"type": "integer", "minimum": 0, "description": "How many files the batch wrote."},
                "revision": {"type": "string", "description": "batch::revision: --expect takes it."},
            }),
            true,
            false,
        ),
        "check" => versioned(
            &[
                ("faults", ARRAY()),
                ("erc", OBJECT()),
                ("schematic", ARRAY()),
                ("symbols", ARRAY()),
                ("style", ARRAY()),
                ("supply", ARRAY()),
                ("doctor", ARRAY()),
                ("errors", COUNT()),
                ("warnings", COUNT()),
                // Whether it passed: the report is the answer either way
                // (ryueda 22.F, schema 3).
                ("passed", BOOL()),
            ],
            &[
                ("release", ARRAY()),
                ("deps", ARRAY()),
                ("bom", ARRAY()),
                ("boards", ARRAY()),
                ("sims", ANY()),
                ("review", ARRAY()),
                ("comments", ARRAY()),
                ("against", OBJECT()),
            ],
        ),
        "diff" => versioned(
            &[
                ("from", OBJECT()),
                ("to", OBJECT()),
                ("designs", ARRAY()),
                ("rails", ARRAY()),
                ("classes", ARRAY()),
                ("blocks", ARRAY()),
                ("library", OBJECT()),
            ],
            &[
                ("manifest", OBJECT()),
                ("erc", OBJECT()),
                ("lint", OBJECT()),
                ("parts", OBJECT()),
                ("style", OBJECT()),
                ("boards", ANY()),
                ("presets", ANY()),
                ("sims", ANY()),
                ("reviews", ANY()),
                ("checklists", ANY()),
                ("comments", ANY()),
                ("netlist", ANY()),
                ("sheets", ANY()),
                ("pdm", ANY()),
                ("deps", ANY()),
                ("pins", ANY()),
            ],
        ),
        "merge.status" => versioned(
            &[
                ("step", STRING()),
                ("ours", OBJECT()),
                ("theirs", OBJECT()),
                ("base", OBJECT()),
                ("clean", BOOL()),
                ("conflicts", ARRAY()),
                ("already_failing", ANY()),
                ("warnings", ARRAY()),
                ("unstaged", ARRAY()),
                ("untracked", ARRAY()),
                ("pending", ANY()),
            ],
            &[("next", ANY())],
        ),
        "release.list" => versioned(
            &[
                ("repository", BOOL()),
                ("release_branch", ANY()),
                ("branch", ANY()),
                ("shallow", BOOL()),
                ("records", ARRAY()),
                ("parts", ARRAY()),
                ("pdm_revision", ANY()),
            ],
            &[("inherited", ARRAY()), ("forked_from", ANY())],
        ),
        "lib.uses" => versioned(
            &[
                ("rev", STRING()),
                ("commit", ANY()),
                ("working", ANY()),
                ("released", ARRAY()),
            ],
            &[],
        ),
        "lib.update" => versioned(
            &[
                ("dry_run", BOOL()),
                ("moved", ARRAY()),
                ("skipped", ARRAY()),
                ("relocked", ANY()),
                ("failing", ARRAY()),
                ("lock_changed", BOOL()),
            ],
            &[("fetched", ANY()), ("revision", STRING())],
        ),
        "resolve" => versioned(&[("refs", ARRAY())], &[]),
        "board.list" => versioned(&[("boards", ARRAY())], &[]),
        // `binary` is the bytes' head on the wire; `out` where the CLI
        // wrote them.
        "render" => versioned(
            &[
                ("block", STRING()),
                ("sheets", ARRAY()),
                ("format", STRING()),
                ("theme", ANY()),
                ("layers", ARRAY()),
            ],
            &[
                ("revision", STRING()),
                ("layer", OBJECT()),
                ("stale", BOOL()),
                ("paper", ANY()),
                ("scale", ANY()),
                ("compare", OBJECT()),
                ("changed", ANY()),
                ("binary", OBJECT()),
                ("out", STRING()),
            ],
        ),
        "board.render" => versioned(
            &[
                ("board", STRING()),
                ("layers", ARRAY()),
                ("side", STRING()),
                ("net", ANY()),
                ("width", COUNT()),
                ("height", COUNT()),
                ("window", ARRAY()),
                ("notices", ARRAY()),
                ("revision", STRING()),
            ],
            &[
                ("compare", OBJECT()),
                ("binary", OBJECT()),
                ("out", STRING()),
            ],
        ),
        "scene" => versioned(
            &[
                ("block", STRING()),
                ("design", ANY()),
                ("layer", ANY()),
                ("layers", ARRAY()),
                ("sheet", STRING()),
                ("name", STRING()),
                ("sheets", ARRAY()),
                ("theme", ANY()),
                ("revision", STRING()),
                ("revisions", OBJECT()),
                ("paper", ANY()),
                ("score", ANY()),
                ("findings", ARRAY()),
                ("pins", ARRAY()),
                ("items", ARRAY()),
                ("owners", ARRAY()),
            ],
            &[
                ("stale", BOOL()),
                ("invalid", OBJECT()),
                ("against", OBJECT()),
                ("counts", ANY()),
                ("leaders", ARRAY()),
                ("blocks", ARRAY()),
                ("ghosts", ARRAY()),
            ],
        ),
        "board.scene" => versioned(
            &[
                ("board", STRING()),
                ("id", STRING()),
                ("name", ANY()),
                ("revision", ANY()),
                ("token", STRING()),
                ("background", ANY()),
                ("copper", ARRAY()),
                ("bbox", ANY()),
                ("layers", ANY()),
                ("owners", ANY()),
                ("ratsnest", ARRAY()),
                ("nets", OBJECT()),
                ("findings", ARRAY()),
                ("unplaced", ARRAY()),
                ("errors", COUNT()),
                ("warnings", COUNT()),
            ],
            &[
                ("lint", OBJECT()),
                ("since", STRING()),
                ("removed", ARRAY()),
                ("whole", BOOL()),
                ("against", OBJECT()),
                ("marks", ANY()),
                ("ghosts", ARRAY()),
                ("leaders", ARRAY()),
                ("counts", ANY()),
                ("diff", OBJECT()),
                ("binary", OBJECT()),
            ],
        ),
        m if crate::proto::WRITES.contains(&m) => object(&[], json!({}), true, true),
        _ => return None,
    })
}
