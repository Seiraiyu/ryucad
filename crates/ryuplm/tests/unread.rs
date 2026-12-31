//! #2550: a placed part whose file ryuplm can't read is said, never left
//! out in silence: by `check`, `bom show` and `index`, and by what builds
//! on the BOM. In process, in a real Git repository.

#![cfg(feature = "cad")]

use ryuplm::proto::Request;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;

const PID: &str = "33333333333333333333333333333333";

fn git(root: &Path, args: &[&str]) {
    let out = Command::new("git")
        .current_dir(root)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .env_remove("GIT_DIR")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A Git repository holding a ryucad project `cad` and a catalogue `plm`.
/// Assembly `top` places `a`, `b` and the assembly `sub`, which places `a`
/// twice; items TOP, SUB and A link `top`, `sub` and `a`. Everything
/// reads, and is committed.
struct Fix {
    _dir: tempfile::TempDir,
    top: PathBuf,
}

fn instance(part: &str) -> Value {
    json!({"format": 4, "kind": "ryucad.feature", "type": "instance", "part": part,
           "rev": "working", "pose": {"origin_m": [0, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]}})
}

impl Fix {
    fn new() -> Fix {
        let dir = tempfile::tempdir().unwrap();
        let top = dir.path().canonicalize().unwrap();
        let f = Fix { _dir: dir, top };
        f.put(
            "ryucad.json",
            json!({"default_unit": "mm", "format": 2, "kind": "ryucad.project", "project": PID}),
        );
        for p in ["a", "b"] {
            f.put(
                &format!("parts/{p}/part.json"),
                json!({"features": ["x"], "format": 1, "kind": "ryucad.part"}),
            );
            f.put(
                &format!("parts/{p}/features/x.json"),
                json!({"format": 1, "kind": "ryucad.feature", "type": "box", "x": "1", "y": "1", "z": "1"}),
            );
        }
        for (asm, kids) in [
            ("top", [("i1", "a"), ("i2", "b"), ("i3", "sub")].as_slice()),
            ("sub", &[("j1", "a"), ("j2", "a")]),
        ] {
            let ids: Vec<&str> = kids.iter().map(|k| k.0).collect();
            f.put(
                &format!("parts/{asm}/part.json"),
                json!({"features": ids, "format": 2, "kind": "ryucad.part", "part_kind": "assembly"}),
            );
            for (i, part) in kids {
                f.put(&format!("parts/{asm}/features/{i}.json"), instance(part));
            }
        }
        git(&f.top, &["init", "-q", "-b", "main"]);
        std::fs::create_dir_all(f.plm()).unwrap();
        ryuplm::server::init(&f.plm(), None).unwrap();
        for (n, part) in [("TOP", "top"), ("SUB", "sub"), ("A", "a")] {
            f.ok("item.create", json!({"number": n}));
            f.ok(
                "item.link",
                json!({"item": n, "product": "ryucad", "project": "../cad", "part": part}),
            );
        }
        f.commit("everything reads");
        f
    }

    fn plm(&self) -> PathBuf {
        self.top.join("plm")
    }

    fn write(&self, rel: &str, bytes: &str) {
        let p = self.top.join("cad").join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    }

    fn put(&self, rel: &str, v: Value) {
        self.write(rel, &ryuplm::canonical::to_string(&v));
    }

    /// Sets the file's format to one no ryuplm reads.
    fn newer(&self, rel: &str) {
        let text = std::fs::read_to_string(self.top.join("cad").join(rel)).unwrap();
        let mut v: Value = serde_json::from_str(&text).unwrap();
        v["format"] = json!(99);
        self.put(rel, v);
    }

    fn commit(&self, why: &str) {
        git(&self.top, &["add", "-A"]);
        git(&self.top, &["commit", "-q", "-m", why]);
    }

    fn ask(&self, method: &str, params: Value) -> ryuplm::error::Result<Value> {
        let req = Request::from_rpc(method, Some(params)).unwrap();
        ryuplm::server::handle_safely(&mut None, None, Some("agent"), &self.plm(), req)
            .map(|a| a.result)
    }

    fn ok(&self, method: &str, params: Value) -> Value {
        self.ask(method, params)
            .unwrap_or_else(|e| panic!("{method}: {e:?}"))
    }

    fn id(&self, n: &str) -> Value {
        self.ok("item.show", json!({"item": n}))["item"]["id"].clone()
    }

    /// `check`'s report, whether or not it passed.
    fn check(&self) -> Value {
        match self.ask("check", json!({})) {
            Ok(v) => v,
            Err(e) => e.details["report"].clone(),
        }
    }

    fn bom(&self, n: &str) -> Value {
        self.ok("bom.get", json!({"item": n}))
    }

    /// The index's lines: the header, each item, the faults.
    fn index_lines(&self) -> Vec<Value> {
        let out = self.top.join("index.jsonl");
        self.ok("index", json!({"out": out}));
        std::fs::read_to_string(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
            .collect()
    }

    /// The index's line of the item numbered `n`.
    fn index(&self, n: &str) -> Value {
        let mut lines = self.index_lines().into_iter();
        lines.find(|v| v["number"] == n).unwrap()
    }
}

/// The `bom_unread` findings of a list.
fn unread(list: &Value) -> Vec<Value> {
    list.as_array()
        .unwrap()
        .iter()
        .filter(|f| f["code"] == "bom_unread")
        .cloned()
        .collect()
}

/// The parts a BOM's lines name.
fn parts(bom: &Value) -> Vec<&str> {
    bom["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["representation"]["part"].as_str().unwrap())
        .collect()
}

const I2: &str = "parts/top/features/i2.json";

#[test]
fn a_bom_that_reads_says_nothing_new() {
    let f = Fix::new();
    assert_eq!(parts(&f.bom("TOP")), ["a", "b", "sub"]);
    assert_eq!(unread(&f.bom("TOP")["findings"]), Vec::<Value>::new());
    let c = f.check();
    assert_eq!(c["errors"], 0, "{c}");
    let i = f.index("TOP");
    assert_eq!((&i["errors"], i.get("findings")), (&json!(0), None), "{i}");
    let d = f.ok("bom.diff", json!({}));
    assert_eq!(d.get("findings"), None, "{d}");
}

/// The issue's case: `check`, `bom show` and `index`, the readable
/// placements beside it still listed.
#[test]
fn a_placement_in_a_newer_format_is_said_and_the_others_listed() {
    let f = Fix::new();
    f.newer(I2);
    let bom = f.bom("TOP");
    assert_eq!(parts(&bom), ["a", "sub"]);
    let said = unread(&bom["findings"]);
    assert_eq!(said.len(), 1, "{bom}");
    let d = &said[0]["details"];
    assert_eq!(said[0]["severity"], "error");
    assert_eq!(d["item"], f.id("TOP"));
    assert_eq!((&d["path"], &d["format"]), (&json!(I2), &json!(99)));
    assert!(d["supported"].as_u64().unwrap() >= 28, "{d}");
    assert_eq!((&d["part"], &d["feature"]), (&json!("top"), &json!("i2")));
    assert_eq!(d["cause"]["code"], "format_too_new");
    // The message says it all alone, naming this program, not ryucad's.
    let m = said[0]["message"].as_str().unwrap();
    for w in ["top", I2, "format 99", "this ryuplm reads up to"] {
        assert!(m.contains(w), "{w}: {m}");
    }
    let c = f.check();
    assert_eq!(unread(&c["faults"]), said, "{c}");
    assert_eq!(c["errors"], 1);
    let i = f.index("TOP");
    assert_eq!((&i["errors"], &i["findings"]), (&json!(1), &json!(said)));
    // The item that places it has it, not the others.
    let i = f.index("SUB");
    assert_eq!((&i["errors"], i.get("findings")), (&json!(0), None));
}

/// The index's `findings` holds both codes as `check` gives them, and is
/// all a reader from before it can meet that is new: the schema, the
/// lines, their order and every other field are what v0.2.2 wrote.
#[test]
fn an_older_reader_of_the_index_can_ignore_its_findings() {
    /// An item's line as v0.2.2 wrote it here, read by name as the
    /// hosted service does: what it doesn't know is passed over.
    #[derive(serde::Deserialize)]
    struct Before {
        id: String,
        number: String,
        errors: u64,
        warnings: u64,
        lines: Vec<Value>,
        links: Vec<Value>,
        labels: Vec<Value>,
    }
    const KEYS: [&str; 10] = [
        "errors", "id", "labels", "lines", "links", "make_buy", "name", "number", "state",
        "warnings",
    ];
    let f = both();
    let all = f.index_lines();
    assert_eq!(all[0]["schema"], 1);
    assert_eq!(all[0]["items"], all.len() - 2);
    assert_eq!(all.last().unwrap(), &json!({"faults": []}));
    let faults = f.check()["faults"].clone();
    for v in &all[1..all.len() - 1] {
        let now: Before = serde_json::from_value(v.clone()).unwrap();
        let mut old = v.clone();
        let said = old.as_object_mut().unwrap().remove("findings");
        let was: Before = serde_json::from_value(old.clone()).unwrap();
        assert_eq!(
            (&now.id, &now.number, now.errors, now.warnings),
            (&was.id, &was.number, was.errors, was.warnings)
        );
        assert_eq!(
            (&now.lines, &now.links, &now.labels),
            (&was.lines, &was.links, &was.labels)
        );
        for k in old.as_object().unwrap().keys() {
            assert!(KEYS.contains(&k.as_str()), "{k}: {old}");
        }
        if now.number != "TOP" {
            assert_eq!(said, None, "{v}");
            continue;
        }
        let said = said.unwrap();
        let want: Vec<&Value> = faults
            .as_array()
            .unwrap()
            .iter()
            .filter(|x| x["code"] == "bom_unread" || x["code"] == "bom_uncounted")
            .collect();
        assert_eq!(json!(want), said, "{v}");
        for code in ["bom_unread", "bom_uncounted"] {
            assert!(want.iter().any(|x| x["code"] == code), "{code}: {v}");
        }
        // Counted as before, not moved out of the counts.
        let of = |severity: &str| {
            let all = faults.as_array().unwrap().iter();
            all.filter(|x| x["details"]["item"] == now.id && x["severity"] == severity)
                .count() as u64
        };
        assert_eq!(
            (now.errors, now.warnings),
            (of("error"), of("warning")),
            "{v}"
        );
    }
}

#[test]
fn a_placement_that_cant_be_read_for_any_other_reason_is_said() {
    // Not JSON; gone though the part lists it; a field that doesn't read.
    let bad = {
        let mut v = instance("b");
        v["rev"] = json!(7);
        ryuplm::canonical::to_string(&v)
    };
    for (bytes, code) in [
        (Some("{"), "invalid_json"),
        (None, "not_found"),
        (Some(bad.as_str()), "invalid_document"),
    ] {
        let f = Fix::new();
        match bytes {
            Some(b) => f.write(I2, b),
            None => std::fs::remove_file(f.top.join("cad").join(I2)).unwrap(),
        }
        let bom = f.bom("TOP");
        assert_eq!(parts(&bom), ["a", "sub"], "{code}");
        let said = unread(&bom["findings"]);
        assert_eq!(said.len(), 1, "{code}: {bom}");
        assert_eq!(said[0]["details"]["path"], I2, "{code}");
        assert_eq!(said[0]["details"]["cause"]["code"], code);
        assert_eq!(unread(&f.check()["faults"]), said, "{code}");
    }
}

/// A pattern copying an instance that doesn't read places copies nobody
/// can count: it is said too, at the pattern's file.
#[test]
fn copies_of_a_placement_that_cant_be_read_are_said() {
    let f = Fix::new();
    f.put(
        "parts/top/features/ring.json",
        json!({"format": 6, "kind": "ryucad.feature", "type": "instance_pattern", "instances": ["i2"],
               "linear": {"direction": "x", "spacing": "10 mm", "count": 3}}),
    );
    f.put(
        "parts/top/part.json",
        json!({"features": ["i1", "i2", "i3", "ring"], "format": 2, "kind": "ryucad.part", "part_kind": "assembly"}),
    );
    f.newer(I2);
    let bom = f.bom("TOP");
    let paths: Vec<Value> = unread(&bom["findings"])
        .iter()
        .map(|x| x["details"]["path"].clone())
        .collect();
    assert_eq!(paths, [I2, "parts/top/features/ring.json"], "{bom}");
}

/// Assembly `top` with a pattern `ring` copying `i2` along `on`.
fn ring(f: &Fix, on: Value) {
    f.put(
        "parts/top/features/ring.json",
        json!({"format": 24, "kind": "ryucad.feature", "type": "instance_pattern",
               "form": "feature", "instances": ["i2"], "on": on}),
    );
    f.put(
        "parts/top/part.json",
        json!({"features": ["i1", "i2", "i3", "ring"], "format": 2, "kind": "ryucad.part", "part_kind": "assembly"}),
    );
}

/// Copies nobody can count here, though every file is sound: said, naming
/// the pattern, but `check` passes and the release goes.
#[test]
fn copies_that_cant_be_counted_here_are_said_and_stop_nothing() {
    for (follows, cause) in [
        ("a fill", "not_found"),
        ("another project's label", "dependency_not_fetched"),
        ("a label", "label_not_official"),
    ] {
        let f = Fix::new();
        if follows == "a fill" {
            f.put(
                "parts/a/part.json",
                json!({"features": ["x", "h", "fl"], "format": 1, "kind": "ryucad.part"}),
            );
            f.put(
                "parts/a/features/h.json",
                json!({"format": 26, "kind": "ryucad.feature", "type": "hole", "form": "simple",
                       "places": {"a": {"at": "origin"}}, "diameter": "3 mm",
                       "depth": "through_all", "targets": ["x"]}),
            );
            f.put(
                "parts/a/features/fl.json",
                json!({"format": 26, "kind": "ryucad.feature", "type": "pattern", "form": "fill",
                       "features": ["h"], "targets": ["x"], "spacing": "10 mm",
                       "face": {"feature": "x", "name": "0123456789abcdef0123456789abcdef"}}),
            );
        } else {
            let mut v = instance("a");
            v["format"] = json!(8);
            v["rev"] = json!({"label": "A"});
            if follows == "a label" {
                // Released, and changed since.
                f.put(
                    "releases/a/A.json",
                    json!({"format": 1, "kind": "ryupdm.release", "label": "A", "part": "a",
                           "project": PID, "content": "0".repeat(64), "properties": {},
                           "results": {}, "supersedes": null,
                           "released_by": {"participant": "person"},
                           "built_with": {"commit": "c0ffee", "ryucad": "0.6.0", "ryukei": "0.6.0"}}),
                );
            } else {
                v["project"] = json!("44444444444444444444444444444444");
            }
            f.put("parts/top/features/i1.json", v);
        }
        ring(&f, json!({"instance": ["i1"], "feature": "fl"}));
        let bom = f.bom("TOP");
        assert_eq!(
            unread(&bom["findings"]),
            Vec::<Value>::new(),
            "{follows}: {bom}"
        );
        let said: Vec<&Value> = bom["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|x| x["code"] == "bom_uncounted")
            .collect();
        assert_eq!(said.len(), 1, "{follows}: {bom}");
        assert_eq!(said[0]["severity"], "warning");
        assert_eq!(said[0]["details"]["feature"], "ring");
        assert_eq!(said[0]["details"]["cause"]["code"], cause, "{bom}");
        let m = said[0]["message"].as_str().unwrap();
        assert!(
            m.contains("pattern ring") && m.contains("unknown, not zero"),
            "{m}"
        );
        // Whether a label is official was never looked up (#2562).
        assert!(!m.contains("official"), "{m}");
        // Whether what it says to do is true: `tests/advice.rs`.
        assert!(
            !m.contains("inspect") && !m.contains("can't be read"),
            "{m}"
        );
        let c = f.check();
        assert_eq!(c["errors"], 0, "{follows}: {c}");
        assert!(c["warnings"].as_u64().unwrap() >= 1, "{c}");
        let cost = f.ok("bom.get", json!({"item": "TOP", "cost": true}));
        assert_eq!(
            cost["sum"]["no_cost"].as_u64().unwrap(),
            cost["lines"].as_array().unwrap().len() as u64 + 1,
            "{cost}"
        );
        f.commit("a ring");
        git(&f.top, &["checkout", "-q", "-b", "rel"]);
        let v = f.ok("release.propose", json!({"items": ["TOP"]}));
        assert_eq!(
            v["proposed"][0]["findings"][0]["code"], "bom_uncounted",
            "{v}"
        );
    }
}

/// One file that can't be read, and a pattern whose copies can't be counted.
fn both() -> Fix {
    let f = Fix::new();
    let mut v = instance("a");
    v["format"] = json!(8);
    v["project"] = json!("44444444444444444444444444444444");
    v["rev"] = json!({"label": "A"});
    f.put("parts/top/features/i1.json", v);
    ring(&f, json!({"instance": ["i1"], "feature": "h"}));
    f.newer("parts/top/features/i3.json");
    f
}

/// Copies that can't be counted here never hide a file that can't be read:
/// both are said, and the release is still refused.
#[test]
fn an_unreadable_file_beside_uncounted_copies_still_stops_a_release() {
    let f = both();
    let bom = f.bom("TOP");
    let has = |code: &str| {
        let all = bom["findings"].as_array().unwrap();
        all.iter().any(|x| x["code"] == code)
    };
    assert!(has("bom_unread") && has("bom_uncounted"), "{bom}");
    assert_eq!(f.check()["errors"], 1);
    f.commit("both");
    git(&f.top, &["checkout", "-q", "-b", "rel"]);
    let e = f
        .ask("release.propose", json!({"items": ["TOP"]}))
        .unwrap_err();
    let said = e.details.to_string();
    assert!(said.contains("bom_unread"), "{said}");
    assert!(!said.contains("bom_uncounted"), "{said}");
}

/// A pattern following a feature whose file doesn't read, or that isn't
/// there, can be mended: an error, at the file to mend.
#[test]
fn copies_that_follow_a_broken_file_are_an_error() {
    let f = Fix::new();
    ring(&f, json!({"instance": ["i1"], "feature": "x"}));
    f.newer("parts/a/features/x.json");
    let said = unread(&f.bom("TOP")["findings"]);
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0]["severity"], "error");
    assert_eq!(said[0]["details"]["path"], "parts/a/features/x.json");
    let m = said[0]["message"].as_str().unwrap();
    assert!(m.contains("pattern ring") && m.contains("format 99"), "{m}");
    let f = Fix::new();
    ring(&f, json!({"instance": ["i1"], "feature": "gone"}));
    let said = unread(&f.bom("TOP")["findings"]);
    assert_eq!(said[0]["severity"], "error", "{said:?}");
    assert_eq!(said[0]["details"]["path"], "parts/top/features/ring.json");
}

/// The assembly's own file: nothing it places is known, and an empty BOM
/// isn't given as a whole one.
#[test]
fn an_assembly_whose_own_file_cant_be_read_is_said() {
    let f = Fix::new();
    f.newer("parts/top/part.json");
    let bom = f.bom("TOP");
    assert_eq!(bom["lines"], json!([]));
    let said = unread(&bom["findings"]);
    assert_eq!(said.len(), 1, "{bom}");
    assert_eq!(said[0]["severity"], "error");
    assert_eq!(said[0]["details"]["path"], "parts/top/part.json");
    assert_eq!(said[0]["details"]["format"], 99);
}

/// A subassembly's unread placement is its own item's, and the whole
/// tree's when the tree is shown.
#[test]
fn a_subassemblys_unread_placement_is_said() {
    let f = Fix::new();
    f.newer("parts/sub/features/j2.json");
    let sub = f.bom("SUB");
    assert_eq!(sub["lines"][0]["quantity"], "1");
    let said = unread(&sub["findings"]);
    assert_eq!(said.len(), 1, "{sub}");
    assert_eq!(said[0]["details"]["item"], f.id("SUB"));
    let deep = f.ok("bom.get", json!({"item": "TOP", "depth": 2}));
    assert_eq!(unread(&deep["findings"]), said);
    assert_eq!(unread(&f.check()["faults"]), said);
    assert_eq!(f.index("SUB")["errors"], 1);
}

/// A placed part whose own file can't be read is still a line, counted;
/// it is said as a warning, since the BOM isn't short.
#[test]
fn a_placed_part_whose_own_file_cant_be_read_is_listed_and_said() {
    for gone in [false, true] {
        let f = Fix::new();
        if gone {
            std::fs::remove_dir_all(f.top.join("cad/parts/b")).unwrap();
        } else {
            f.newer("parts/b/part.json");
        }
        let bom = f.bom("TOP");
        assert_eq!(parts(&bom), ["a", "b", "sub"]);
        let said = unread(&bom["findings"]);
        assert_eq!(said.len(), 1, "{bom}");
        assert_eq!(said[0]["severity"], "warning");
        let d = &said[0]["details"];
        assert_eq!(
            (&d["child"], &d["path"]),
            (&json!("b"), &json!("parts/b/part.json"))
        );
        assert_eq!(f.check()["errors"], 0);
    }
}

/// `bom diff` says which side is short, even when no line differs.
#[test]
fn a_bom_diff_says_which_side_is_short() {
    let f = Fix::new();
    f.newer(I2);
    let sides = |v: &Value| -> Vec<Value> {
        unread(&v["findings"])
            .iter()
            .map(|x| x["side"].clone())
            .collect()
    };
    let d = f.ok("bom.diff", json!({}));
    // `b` isn't there to be read: it is unread, never removed.
    assert_eq!(
        d["summary"],
        json!({"added": 0, "removed": 0, "changed": 0, "unread": 1}),
        "{d}"
    );
    assert_eq!(d["items"][0]["removed"], json!([]));
    assert_eq!(d["items"][0]["unread"][0]["representation"]["part"], "b");
    assert_eq!(sides(&d), ["to"], "{d}");
    f.commit("a newer format");
    let d = f.ok("bom.diff", json!({"item": "TOP"}));
    assert_eq!(d["items"], json!([]));
    assert_eq!(sides(&d), ["from", "to"], "{d}");
    // Read again: not added since either, against the short side.
    f.put(I2, instance("b"));
    let d = f.ok("bom.diff", json!({"item": "TOP"}));
    assert_eq!(d["summary"]["added"], 0, "{d}");
    assert_eq!(d["items"][0]["unread"][0]["representation"]["part"], "b");
    // One placement of two unread: the count isn't said to have changed.
    f.commit("read again");
    f.newer("parts/sub/features/j2.json");
    let d = f.ok("bom.diff", json!({"item": "SUB"}));
    assert_eq!(
        d["items"][0]["unread"][0]["quantity"],
        json!({"from": "2", "to": "1"}),
        "{d}"
    );
    assert_eq!(d["items"][0]["changed"], json!([]));
    // A short side counts too few, never too many: more is a change.
    for (j, part) in [("j3", "a"), ("j4", "a")] {
        f.put(&format!("parts/sub/features/{j}.json"), instance(part));
    }
    let sub = |ids: &[&str]| {
        f.put(
            "parts/sub/part.json",
            json!({"features": ids, "format": 2, "kind": "ryucad.part", "part_kind": "assembly"}),
        )
    };
    sub(&["j1", "j2", "j3", "j4"]);
    let d = f.ok("bom.diff", json!({"item": "SUB"}));
    assert_eq!(
        d["items"][0]["changed"][0]["quantity"],
        json!({"from": "2", "to": "3"}),
        "{d}"
    );
    assert_eq!(d["items"][0].get("unread"), None, "{d}");
    sub(&["j1", "j2"]);
    for j in ["j3", "j4"] {
        std::fs::remove_file(f.top.join(format!("cad/parts/sub/features/{j}.json"))).unwrap();
    }
    f.put("parts/sub/features/j2.json", instance("a"));
    // Another item's diff isn't short.
    let d = f.ok("bom.diff", json!({"item": "SUB"}));
    assert_eq!(d.get("findings"), None, "{d}");
}

/// A second unread placement is new since a base with one already.
#[test]
fn a_check_against_a_base_tells_two_unread_placements_apart() {
    let f = Fix::new();
    f.newer(I2);
    f.commit("one");
    f.newer("parts/top/features/i1.json");
    let e = f.ask("check", json!({"against": "HEAD"})).unwrap_err();
    let new: Vec<(Value, Value)> = unread(&e.details["report"]["faults"])
        .iter()
        .map(|x| (x["details"]["path"].clone(), x["new"].clone()))
        .collect();
    assert_eq!(
        new,
        [
            (json!("parts/top/features/i1.json"), json!(true)),
            (json!(I2), json!(false)),
        ]
    );
}

#[test]
fn where_used_says_which_parents_it_couldnt_read_whole() {
    let f = Fix::new();
    f.newer("parts/sub/features/j2.json");
    let v = f.ok(
        "bom.where_used",
        json!({"item": "A", "working": true, "no_dependents": true}),
    );
    assert_eq!(v["working"].as_array().unwrap().len(), 2, "{v}");
    let said = unread(&v["problems"]);
    assert_eq!(said.len(), 1, "{v}");
    assert_eq!(said[0]["details"]["item"], f.id("SUB"));
}

#[test]
fn an_incomplete_bom_isnt_released() {
    let f = Fix::new();
    f.newer(I2);
    f.commit("a newer format");
    git(&f.top, &["checkout", "-q", "-b", "rel"]);
    let e = f
        .ask("release.propose", json!({"items": ["TOP"]}))
        .unwrap_err();
    assert_eq!(json!(e.code), "release_not_ready");
    assert_eq!(unread(&e.details["problems"]).len(), 1, "{e:?}");
    let v = f.ok("release.propose", json!({"all": true, "dry_run": true}));
    let ready: Vec<&Value> = v["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["ready"] == true)
        .map(|x| &x["item"])
        .collect();
    assert_eq!(ready.len(), 2, "SUB and A read whole: {v}");
    assert!(!ready.contains(&&f.id("TOP")));
}

/// An item whose representation can't be read at all may be released, as
/// before (its project may just not be on this machine), and is told.
#[test]
fn a_release_beside_an_unresolved_link_says_so() {
    let f = Fix::new();
    git(&f.top, &["checkout", "-q", "-b", "rel"]);
    std::fs::rename(f.top.join("cad"), f._dir.path().join(".away")).unwrap();
    for dry in [true, false] {
        let v = f.ok("release.propose", json!({"items": ["TOP"], "dry_run": dry}));
        let row = &v[if dry { "items" } else { "proposed" }][0];
        assert_eq!(row["findings"][0]["code"], "item_link_unresolved", "{v}");
    }
}

#[test]
fn costs_and_compliance_of_an_incomplete_bom_say_so() {
    let f = Fix::new();
    f.ok(
        "settings.edit",
        json!({"regulation": "rohs", "regulation_title": "EU RoHS"}),
    );
    f.ok("settings.edit", json!({"currency": "USD"}));
    f.ok(
        "compliance.declare",
        json!({"items": ["A"], "regulation": "rohs", "status": "compliant"}),
    );
    f.ok("cost.set", json!({"items": ["A"], "amount": "2"}));
    f.newer("parts/sub/features/j2.json");
    // SUB's one line left is priced and compliant; the BOM still isn't whole.
    let v = f.ok("bom.get", json!({"item": "SUB", "cost": true}));
    assert_eq!(v["sum"], json!({"currencies": {"USD": "2"}, "no_cost": 1}));
    // Rolled up, TOP: `b` has no item, and SUB's own missing line.
    let v = f.ok("bom.get", json!({"item": "TOP", "rolled": true}));
    assert_eq!(v["sum"]["no_cost"], 2, "{v}");
    let v = f.ok("compliance.show", json!({"item": "SUB"}));
    let r = &v["regulations"][0];
    assert_eq!(r["effective"], "unknown", "{v}");
    assert_eq!(r["unknown"][0]["why"], "unreadable", "{v}");
}
