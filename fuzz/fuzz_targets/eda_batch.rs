//! ryueda's batch (15.B) from bytes: up to eight ops from a menu of
//! writes to nets and rails over a small project, run as one batch and
//! one by one on two copies of it. Either both end with the same files,
//! or the batch is refused at op i with nothing written and the
//! one-by-one run is refused at the same op with the same code. Any
//! panic is a bug.

#![no_main]

use libfuzzer_sys::fuzz_target;
use ryueda::proto::Call;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// One op of the menu: `b` picks the method, `k` the net or rail.
fn op(b: u8, k: u8) -> (String, Value) {
    let n = format!("n{}", k % 4);
    let r = format!("r{}", k % 3);
    let (m, p) = match b % 6 {
        0 => ("net.add", json!({"block": "b", "name": n.to_uppercase(), "id": n})),
        1 => ("net.delete", json!({"net": format!("b/{n}")})),
        2 => ("net.rename", json!({"net": format!("b/{n}"), "name": format!("X{k}")})),
        3 => ("rail.add", json!({"name": r.to_uppercase(), "id": r})),
        4 => ("rail.edit", json!({"rail": r, "name": format!("R{k}")})),
        _ => ("rail.delete", json!({"rail": r})),
    };
    (m.to_owned(), p)
}

/// A folder of its own under the system's temporary folder.
fn scratch(what: &str) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    std::env::temp_dir().join(format!(
        "ryueda-fuzz-batch-{}-{what}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ))
}

fn call(root: &Path, method: &str, params: Value) -> ryueda::error::Result<Value> {
    let c = Call::from_rpc(method, Some(params))?;
    ryueda::server::handle_call(&mut None, None, None, root, c, &Default::default())
        .map(|a| a.result)
}

/// A project with block `b`.
fn project(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    ryueda::server::init(dir, Some(ryueda::units::Unit::Mm), false).unwrap();
    call(dir, "block.create", json!({"name": "B", "id": "b"})).unwrap();
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let t = to.join(e.file_name());
        if e.path().is_dir() {
            copy(&e.path(), &t);
        } else {
            std::fs::copy(e.path(), t).unwrap();
        }
    }
}

/// Every project file and its bytes.
fn files(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            let rel = p.strip_prefix(root).unwrap().to_string_lossy().into_owned();
            out.insert(rel, std::fs::read(&p).unwrap());
        }
    }
    out
}

fuzz_target!(|data: &[u8]| {
    let ops: Vec<(String, Value)> = data
        .chunks(2)
        .take(8)
        .map(|c| op(c[0], c.get(1).copied().unwrap_or(0)))
        .collect();
    let (a, b) = (scratch("batch"), scratch("single"));
    project(&a);
    // A copy, so both have the one project ID.
    copy(&a, &b);
    let before = files(&a);
    let batch = json!({"ops": ops.iter()
        .map(|(m, p)| json!({"method": m, "params": p}))
        .collect::<Vec<_>>()});
    let batched = call(&a, "batch", batch);
    let mut single = Ok(());
    for (i, (m, p)) in ops.iter().enumerate() {
        if let Err(e) = call(&b, m, p.clone()) {
            single = Err((i, e));
            break;
        }
    }
    match (batched, single) {
        (Ok(_), Ok(())) => {
            let (fa, fb) = (files(&a), files(&b));
            let differ: Vec<&String> = fa
                .keys()
                .chain(fb.keys())
                .filter(|k| fa.get(*k) != fb.get(*k))
                .collect();
            assert!(differ.is_empty(), "the batch wrote other files: {differ:?}");
        }
        (Err(e), Err((i, one))) => {
            assert_eq!(
                (e.details["op"].as_u64(), e.code),
                (Some(i as u64), one.code),
                "batch {e:?} vs one by one {one:?}"
            );
            assert_eq!(files(&a), before, "a refused batch wrote");
        }
        (x, y) => panic!("batch {x:?} vs one by one {y:?}"),
    }
    let _ = std::fs::remove_dir_all(&a);
    let _ = std::fs::remove_dir_all(&b);
});
