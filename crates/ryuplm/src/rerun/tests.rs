use super::*;
use crate::Plm;
use crate::error::Code;
use crate::notify::Topic;
use crate::proto::Request;
use ryu_doc::testing::{save_anew_before_writing, save_before_writing};
use ryu_session::activity::{EntryKind, FileChange};
use ryu_session::live::Live;
use ryu_session::notify::Topics;
use serde_json::{Value, json};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

thread_local! {
    /// Whether this thread runs every write twice.
    pub(super) static TWICE: Cell<bool> = const { Cell::new(false) };
    /// Whether this thread's IDs are random, whatever the seed says.
    pub(crate) static UNSEEDED: Cell<bool> = const { Cell::new(false) };
    /// What the tries taken back on this thread had written.
    pub(super) static ABANDONED: RefCell<Vec<FileChange>> = const { RefCell::new(Vec::new()) };
}

fn call(
    s: &mut Session,
    live: Option<&mut Live<Plm>>,
    method: &str,
    params: Value,
) -> Result<Value> {
    let r = Request::from_rpc(method, Some(params))?;
    crate::server::answer(s, live, None, r).map(|a| a.result)
}

/// A catalogue with the items P-1 and P-2.
fn project() -> (tempfile::TempDir, Session) {
    let (dir, root) = crate::server::tests::catalogue();
    let mut s = Session::open(&root).unwrap();
    for n in ["P-1", "P-2"] {
        call(&mut s, None, "item.create", json!({"number": n})).unwrap();
    }
    (dir, s)
}

fn at(s: &Session, rel: &str) -> PathBuf {
    crate::session::path_of(s.root(), rel)
}

/// The file of the item `number`.
fn item(s: &Session, number: &str) -> String {
    let mut all = s.catalogue().items.iter();
    let (id, _) = all.find(|(_, i)| i.number == number).unwrap();
    crate::ids::item_path(id)
}

fn json_at(s: &Session, rel: &str) -> Value {
    serde_json::from_slice(&std::fs::read(at(s, rel)).unwrap()).unwrap()
}

/// Every catalogue file and its bytes.
fn on_disk(s: &Session) -> BTreeMap<String, Vec<u8>> {
    let files = crate::session::current(s.root()).unwrap();
    files.into_iter().map(|(p, b)| (p, b.to_vec())).collect()
}

/// Has an editor save `rel` `n` times, each as a request is about to write
/// it, its description 0, then 1, …. Gives the last.
fn saves(s: &Session, rel: &str, n: u32) -> Vec<u8> {
    let mut last = Vec::new();
    for k in 0..n {
        let mut v = json_at(s, rel);
        v["description"] = json!(format!("{k}"));
        last = crate::canonical::to_string(&v).into_bytes();
        save_before_writing(&at(s, rel), last.clone());
    }
    last
}

fn kinds(live: &Live<Plm>) -> Vec<EntryKind> {
    live.log.entries().map(|e| e.kind).collect()
}

fn named() -> Value {
    json!({"item": "P-1", "name": "Bracket"})
}

/// #2747: a file saved after the request read it was replaced, and the
/// person's edit lost. Now both are there, and `undo` takes back the
/// request's alone.
#[test]
fn an_edit_saved_meanwhile_is_kept_and_the_request_runs_on_top() {
    let (_dir, mut s) = project();
    let p1 = item(&s, "P-1");
    let mut live = Live::<Plm>::default();
    let theirs = saves(&s, &p1, 1);
    call(&mut s, Some(&mut live), "item.edit", named()).unwrap();
    let v = json_at(&s, &p1);
    assert_eq!(
        (&v["description"], &v["name"]),
        (&json!("0"), &json!("Bracket"))
    );
    assert_eq!(kinds(&live), [EntryKind::External, EntryKind::Change]);
    call(&mut s, Some(&mut live), "undo", json!({})).unwrap();
    assert_eq!(std::fs::read(at(&s, &p1)).unwrap(), theirs);
}

/// Some tools save a file by deleting it and writing it again: gone
/// just as the request comes to write it, it is waited for, and the
/// request runs on top of it (#2779, #2747).
#[test]
fn a_file_deleted_and_written_again_meanwhile_is_waited_for() {
    let (_dir, mut s) = project();
    let p1 = item(&s, "P-1");
    let mut live = Live::<Plm>::default();
    let mut v = json_at(&s, &p1);
    v["description"] = json!("theirs");
    save_anew_before_writing(&at(&s, &p1), crate::canonical::to_string(&v));
    call(&mut s, Some(&mut live), "item.edit", named()).unwrap();
    let v = json_at(&s, &p1);
    assert_eq!(v["description"], "theirs", "{v}");
    assert_eq!(v["name"], "Bracket", "{v}");
    assert_eq!(kinds(&live), [EntryKind::External, EntryKind::Change]);
}

/// The same with no daemon, met twice.
#[test]
fn a_request_in_process_keeps_the_edit_too() {
    let (_dir, mut s) = project();
    let p1 = item(&s, "P-1");
    saves(&s, &p1, 2);
    call(&mut s, None, "item.edit", named()).unwrap();
    let v = json_at(&s, &p1);
    assert_eq!(
        (&v["description"], &v["name"]),
        (&json!("1"), &json!("Bracket"))
    );
}

/// Three tries that each meet a change: `conflict`, the last edit kept,
/// every other file as it was, nothing to undo, and the session holding
/// what the files do. Whichever of the two items is written first, one of
/// the two rounds has the other's file in place when it meets the change.
#[test]
fn the_third_change_met_is_a_conflict_that_keeps_nothing_of_the_request() {
    for met in ["P-1", "P-2"] {
        let (_dir, mut s) = project();
        let mut live = Live::<Plm>::default();
        let rel = item(&s, met);
        let mut want = on_disk(&s);
        want.insert(rel.clone(), saves(&s, &rel, 3));
        let cost = json!({"items": ["P-1", "P-2"], "amount": "1.5", "currency": "EUR"});
        let e = call(&mut s, Some(&mut live), "cost.set", cost.clone()).unwrap_err();
        assert_eq!(e.code, Code::Conflict, "{e:?}");
        assert_eq!(
            (&e.details["path"], &e.details["tries"]),
            (&json!(rel), &json!(3))
        );
        assert!(e.message.starts_with("Changed since you read it"), "{e:?}");
        assert_eq!(on_disk(&s), want);
        // Each time theirs is logged as from outside, and only theirs.
        assert_eq!(kinds(&live), [EntryKind::External; 3]);
        for entry in live.log.entries() {
            let said = entry.to_json().to_string();
            assert!(said.contains(&rel), "{said}");
            assert_eq!(said.matches("items/").count(), 1, "{said}");
        }
        let e = call(&mut s, Some(&mut live), "undo", json!({})).unwrap_err();
        assert_eq!(e.code, Code::NothingToUndo);
        let shown = call(&mut s, None, "item.show", json!({"item": met})).unwrap();
        assert!(!shown.to_string().contains("1.5"), "{shown}");
        call(&mut s, Some(&mut live), "cost.set", cost).unwrap();
        assert_eq!(json_at(&s, &rel)["description"], "2");
    }
}

/// An undo or a redo that meets a change leaves it, and says so as it does
/// for one saved before it was asked.
#[test]
fn an_undo_or_redo_leaves_what_was_saved_meanwhile() {
    for method in ["undo", "redo"] {
        let (_dir, mut s) = project();
        let p1 = item(&s, "P-1");
        let mut live = Live::<Plm>::default();
        call(&mut s, Some(&mut live), "item.edit", named()).unwrap();
        if method == "redo" {
            call(&mut s, Some(&mut live), "undo", json!({})).unwrap();
        }
        let theirs = saves(&s, &p1, 1);
        let e = call(&mut s, Some(&mut live), method, json!({})).unwrap_err();
        assert_eq!(e.code, Code::UndoConflict, "{method}: {e:?}");
        assert_eq!(std::fs::read(at(&s, &p1)).unwrap(), theirs, "{method}");
    }
}

/// The IDs a try made that is taken back are nobody's: neither an answer,
/// a notification, the activity log nor a file holds one.
#[test]
fn an_id_from_a_try_taken_back_is_never_seen() {
    let (_dir, mut s) = project();
    let mut live = Live::<Plm>::default();
    let sub = live.hub.subscribe("p-x", Topic::ALL);
    call(&mut s, Some(&mut live), "project.info", json!({})).unwrap();
    ABANDONED.with_borrow_mut(Vec::clear);
    let eco =
        json!({"number": "E-1", "title": "t", "priority": "low", "change_type": "corrective"});
    let mut seen = Vec::new();
    for (method, params) in [
        ("item.create", json!({"number": "P-3"})),
        ("eco.create", eco),
    ] {
        TWICE.set(true);
        UNSEEDED.set(true);
        let answer = call(&mut s, Some(&mut live), method, params);
        TWICE.set(false);
        UNSEEDED.set(false);
        let answer = answer.unwrap_or_else(|e| panic!("{method}: {e:?}"));
        seen.push(answer.to_string());
    }
    let told = sub.drain();
    assert!(
        told.iter().any(|t| t.contains("project.changed")),
        "{told:?}"
    );
    seen.extend(told.iter().map(|t| t.to_string()));
    for e in live.log.entries() {
        seen.push(e.to_json().to_string());
        seen.extend(e.files.iter().map(|f| f.path.clone()));
    }
    seen.extend(on_disk(&s).into_keys());
    let ids: BTreeSet<String> = ABANDONED
        .take()
        .iter()
        .filter(|f| f.before.is_none())
        .filter_map(|f| Path::new(&f.path).file_stem()?.to_str().map(str::to_owned))
        .collect();
    assert_eq!(ids.len(), 2, "{ids:?}");
    for id in ids {
        let met: Vec<&String> = seen.iter().filter(|t| t.contains(&id)).collect();
        assert!(met.is_empty(), "{id} in {met:?}");
    }
}

/// The methods [`Request::mutates`] names, as proto.rs writes them: a new
/// write can't be left out of the test below.
fn writes() -> BTreeSet<String> {
    let src = include_str!("../proto.rs");
    let body = src.split("pub fn mutates").nth(1).unwrap();
    let body = body.split("=> true").next().unwrap();
    let names: BTreeSet<&str> = body
        .split("Request::")
        .skip(1)
        .filter_map(|s| s.split_whitespace().next())
        .collect();
    let mut out = BTreeSet::new();
    for s in src.split("#[serde(rename = \"").skip(1) {
        let (method, rest) = s.split_once("\")]").unwrap();
        let variant = rest.split_whitespace().next().unwrap_or_default();
        if names.contains(variant) {
            out.insert(method.to_owned());
        }
    }
    assert_eq!(out.len(), names.len(), "{names:?} {out:?}");
    out
}

/// Every write does the same run again: [`Twice`] panics on one that
/// doesn't. Undo and redo never run twice here, as they take the log's
/// entry; the test above has them meet a change.
#[test]
fn every_write_can_be_run_again() {
    let (dir, mut s) = project();
    let root = s.root().to_path_buf();
    let git = |args: &[&str]| {
        let who = ["-c", "user.name=T", "-c", "user.email=t@example.com"];
        let r = std::process::Command::new("git")
            .args(who)
            .args(args)
            .current_dir(&root)
            .status();
        assert!(r.unwrap().success(), "{args:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    let out = tempfile::tempdir().unwrap();
    let file = |name: &str, text: &str| {
        let p = out.path().join(name);
        std::fs::write(&p, text).unwrap();
        p.to_str().unwrap().to_owned()
    };
    let (spec, newer) = (file("spec.pdf", "%PDF one"), file("newer.pdf", "%PDF two"));
    let csv = file(
        "items.csv",
        "PN,Name,Parent,Qty\nA-1,Top,,\nA-2,Leg,A-1,4\n",
    );
    let mapping = json!({
        "bom": {"parent": "Parent", "quantity": "Qty"},
        "fields": {"name": {"from": "Name"}, "number": {"from": "PN"}},
        "format": 1, "key": "PN", "kind": "ryuplm.import", "numbers": "keep",
        "reader": {"delimiter": ",", "file": "items*.csv", "type": "csv"}});
    std::fs::create_dir_all(s.root().join("imports")).unwrap();
    std::fs::write(
        s.root().join("imports/erp.json"),
        crate::canonical::to_string(&mapping),
    )
    .unwrap();
    let project = json!(s.catalogue().manifest.project);
    let disposed = |more: Value| {
        let mut v = json!({"eco": "E-1", "stock": "use_as_is", "wip": "use_as_is",
            "field": "use_as_is", "effectivity": "immediate"});
        v.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        v
    };
    let pin = json!({"drive_id": "f1", "revision": "r2", "name": "Spec.pdf",
        "media_type": "application/pdf", "size": 3, "blake3": "a".repeat(64)});
    let first = |s: &Session| {
        let p1 = json_at(s, &item(s, "P-1"));
        p1["bom"][0]["line"].as_str().unwrap().to_owned()
    };
    let mut done = BTreeSet::new();
    let mut run = |s: &mut Session, method: &str, params: Value| {
        TWICE.set(true);
        UNSEEDED.set(true);
        let r = call(s, None, method, params);
        TWICE.set(false);
        UNSEEDED.set(false);
        r.unwrap_or_else(|e| panic!("{method}: {e:?}"));
        done.insert(method.to_owned());
    };
    for (method, params) in [
        ("item.create", json!({"number": "P-3"})),
        ("item.edit", named()),
        ("item.renumber", json!({"item": "P-3", "number": "P-4"})),
        (
            "item.link",
            json!({"item": "P-4", "product": "ryucad", "project": project, "part": "top"}),
        ),
        ("item.unlink", json!({"item": "P-4", "product": "ryucad"})),
        (
            "bom.add",
            json!({"item": "P-1", "child": "P-2", "quantity": "2"}),
        ),
        (
            "document.add",
            json!({"file": spec, "number": "D-1", "title": "Spec"}),
        ),
        (
            "document.add",
            json!({"drive": pin, "storage": "service", "number": "D-2", "title": "Shared"}),
        ),
        (
            "document.edit",
            json!({"document": "D-1", "description": "d"}),
        ),
        (
            "document.renumber",
            json!({"document": "D-1", "number": "D-3"}),
        ),
        (
            "document.replace",
            json!({"document": "D-3", "file": newer}),
        ),
        (
            "document.sync",
            json!({"document": "D-2", "pin": {"drive_id": "f1", "revision": "r3",
            "name": "Spec.pdf", "media_type": "application/pdf", "size": 4, "blake3": "b".repeat(64)}}),
        ),
        (
            "document.attach",
            json!({"document": "D-3", "items": ["P-1", "P-2"]}),
        ),
        (
            "document.detach",
            json!({"document": "D-3", "items": ["P-2"]}),
        ),
        (
            "document.move",
            json!({"document": "D-3", "storage": "service"}),
        ),
        (
            "eco.create",
            json!({"number": "E-1", "title": "t", "priority": "low", "change_type": "corrective"}),
        ),
        ("eco.edit", json!({"eco": "E-1", "reason": "r"})),
        ("eco.affect", disposed(json!({"parts": ["P-1", "P-2"]}))),
        ("eco.unaffect", json!({"eco": "E-1", "parts": ["P-2"]})),
        ("eco.documents", json!({"eco": "E-1", "documents": ["D-3"]})),
        (
            "eco.closes",
            json!({"eco": "E-1", "issues": ["acme/parts#7"]}),
        ),
        (
            "eco.row",
            json!({"eco": "E-1", "item": "P-1", "row": "own:x", "stock": "scrap",
                "wip": "scrap", "field": "scrap"}),
        ),
        (
            "eco.resolve",
            json!({"eco": "E-1", "status": "cancelled", "text": "no"}),
        ),
        ("settings.edit", json!({"class": "machined"})),
        (
            "settings.edit",
            json!({"regulation": "rohs", "regulation_title": "RoHS"}),
        ),
        (
            "compliance.declare",
            json!({"items": ["P-1", "P-2"], "regulation": "rohs", "status": "compliant"}),
        ),
        (
            "compliance.clear",
            json!({"items": ["P-1"], "regulation": "rohs"}),
        ),
        (
            "cost.set",
            json!({"items": ["P-1", "P-2"], "amount": "1.5", "currency": "EUR"}),
        ),
        ("cost.clear", json!({"items": ["P-2"]})),
        ("import.guess", json!({"file": csv, "save": "guessed"})),
        ("import.run", json!({"name": "erp", "file": csv})),
        // Not once it is committed: it is implemented then.
        ("eco.remove", json!({"eco": "E-1"})),
        ("release.propose", json!({"items": ["P-2"]})),
    ] {
        run(&mut s, method, params);
    }
    // Only an official release can be made obsolete.
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "Release A"]);
    run(
        &mut s,
        "release.obsolete",
        json!({"item": "P-2", "label": "A"}),
    );
    let line = first(&s);
    run(
        &mut s,
        "bom.edit",
        json!({"item": "P-1", "line": line, "quantity": "3"}),
    );
    run(&mut s, "bom.remove", json!({"item": "P-1", "line": line}));
    run(
        &mut s,
        "document.remove",
        json!({"document": "D-3", "detach": true}),
    );
    run(&mut s, "item.delete", json!({"item": "P-4"}));
    drop(dir);
    let mut want = writes();
    for covered_above in ["undo", "redo"] {
        assert!(want.remove(covered_above));
    }
    let left: Vec<&String> = want.difference(&done).collect();
    assert!(left.is_empty(), "run these twice here too: {left:?}");
}
