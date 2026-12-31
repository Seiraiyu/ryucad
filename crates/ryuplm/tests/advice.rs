//! What `bom_uncounted` tells its reader to do is true: each command its
//! message names is run, with ryucad's own binary, and gives what the
//! message promises (#2550). The projects are made with ryucad too.

#![cfg(feature = "cad")]

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;

#[path = "support/ryucad.rs"]
mod ryucad;

const LIB: &str = "44444444444444444444444444444444";
const CAD: &str = "33333333333333333333333333333333";

/// A folder with everything a run writes, the caches included.
struct Fix {
    _dir: tempfile::TempDir,
    top: PathBuf,
}

impl Fix {
    fn run(&self, exe: &Path, dir: &str, args: &[&str]) -> (bool, Value) {
        let out = Command::new(exe)
            .current_dir(self.top.join(dir))
            .args(args)
            .env("HOME", &self.top)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("RYUCAD_CACHE_DIR", self.top.join("cache"))
            .env("RYUCAD_DEPS_DIR", self.top.join("deps"))
            .env("RYUCAD_NO_DAEMON", "1")
            .env("RYUPLM_NO_DAEMON", "1")
            .output()
            .unwrap();
        let v = serde_json::from_slice(&out.stdout)
            .unwrap_or_else(|e| panic!("{args:?}: {e}: {out:?}"));
        (out.status.success(), v)
    }

    fn cad(&self, dir: &str, args: &[&str]) -> Value {
        let (ok, v) = self.run(&ryucad::ryucad_exe(), dir, args);
        assert!(ok, "ryucad {args:?}: {v}");
        v["result"].clone()
    }

    fn plm(&self, args: &[&str]) -> Value {
        let (ok, v) = self.run(Path::new(env!("CARGO_BIN_EXE_ryuplm")), "work/plm", args);
        assert!(ok, "ryuplm {args:?}: {v}");
        v["result"].clone()
    }

    fn git(&self, dir: &str, args: &[&str]) {
        let out = Command::new("git")
            .current_dir(self.top.join(dir))
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
    }

    fn commit(&self, dir: &str, why: &str) {
        self.git(dir, &["add", "-A"]);
        self.git(dir, &["commit", "-q", "-m", why]);
    }

    fn write(&self, rel: &str, v: Value) {
        std::fs::write(self.top.join(rel), ryuplm::canonical::to_string(&v)).unwrap();
    }

    /// A ryucad project `id` in `dir` whose plate `a` has a hole `h`, a
    /// linear pattern `lin` of three and a fill `fl` of it.
    fn project(&self, dir: &str, id: &str) {
        std::fs::create_dir_all(self.top.join(dir)).unwrap();
        self.write(
            &format!("{dir}/ryucad.json"),
            json!({"default_unit": "mm", "format": 2, "kind": "ryucad.project", "project": id}),
        );
        self.cad(dir, &["part", "create", "a"]);
        let mut add = vec!["feature", "add", "a", "box", "--id", "x"];
        add.extend(["--param", "x=60", "--param", "y=40", "--param", "z=5"]);
        add.push("--origin=-30mm,-20mm,-5mm");
        self.cad(dir, &add);
        let part = self.cad(dir, &["inspect", "a"]);
        let faces = part["bodies"][0]["faces"].as_array().unwrap();
        let top = faces
            .iter()
            .find(|f| f["surface"]["frame"]["z"][2].as_f64() == Some(1.0))
            .unwrap();
        let top = format!("a/x/{}", top["name"].as_str().unwrap());
        let mut add = vec!["feature", "add", "a", "hole", "--id", "h", "--target", "x"];
        add.extend(["--diameter", "3", "--depth", "through_all"]);
        add.extend(["--face", &top, "--at", "origin"]);
        self.cad(dir, &add);
        let mut add = vec!["feature", "add", "a", "pattern", "--id", "lin"];
        add.extend(["--seed", "h", "--form", "linear", "--direction", "x"]);
        add.extend(["--spacing", "8", "--count", "3"]);
        self.cad(dir, &add);
        let mut add = vec!["feature", "add", "a", "pattern", "--id", "fl"];
        add.extend(["--seed", "h", "--form", "fill", "--fill-face", &top]);
        add.extend(["--spacing", "10", "--after", "h"]);
        self.cad(dir, &add);
    }

    /// Releases part `a` of the project in `dir` as A, then changes it, so
    /// the working files no longer are the release.
    fn release(&self, dir: &str) {
        self.cad(dir, &["props", "set", "a", "number=100-1"]);
        self.commit(dir, "ready");
        self.cad(dir, &["release", "propose", "a"]);
        self.commit(dir, "release a A");
        self.cad(dir, &["feature", "edit", "a", "lin", "--count", "2"]);
        self.commit(dir, "towards B");
    }

    /// Assembly `top` of `work/cad`: `i1` places `of`, `i2` the pin `b`.
    fn assembly(&self, of: &[&str]) {
        let dir = "work/cad";
        self.cad(dir, &["part", "create", "b"]);
        let mut add = vec!["feature", "add", "b", "cylinder", "--id", "c"];
        add.extend(["--param", "radius=1", "--param", "height=8"]);
        self.cad(dir, &add);
        self.cad(dir, &["part", "create", "top", "--assembly"]);
        let mut add = vec!["feature", "add", "top", "instance", "--id", "i1", "--fixed"];
        add.extend(of);
        self.cad(dir, &add);
        let mut add = vec!["feature", "add", "top", "instance", "--id", "i2", "--fixed"];
        add.extend(["--of", "b"]);
        self.cad(dir, &add);
    }

    /// `top`'s pattern `ring`, copying `i2` along `lin`.
    fn along_lin(&self) {
        let mut add = vec!["feature", "add", "top", "instance_pattern", "--id", "ring"];
        add.extend([
            "--instance",
            "i2",
            "--form",
            "feature",
            "--on",
            "top/i1/lin",
        ]);
        self.cad("work/cad", &add);
    }

    fn catalogue(&self) {
        std::fs::create_dir_all(self.top.join("work/plm")).unwrap();
        self.plm(&["init"]);
        self.plm(&["item", "create", "TOP"]);
        self.plm(&["item", "link", "TOP", "ryucad", CAD, "top"]);
    }

    /// TOP's one `bom_uncounted` message, `None` when nothing is said.
    fn said(&self) -> Option<String> {
        let bom = self.plm(&["bom", "show", "TOP"]);
        let all: Vec<&Value> = bom["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["code"] != "bom_item_missing" && f["code"] != "bom_unlinked")
            .collect();
        assert!(all.len() < 2, "{bom}");
        all.first().map(|f| {
            assert_eq!(f["code"], "bom_uncounted", "{bom}");
            f["message"].as_str().unwrap().to_owned()
        })
    }

    /// Runs `command`, which a message names, in the assembly's project.
    fn follow(&self, command: &str) -> (bool, Value) {
        let mut words = command.split(' ');
        assert_eq!(words.next(), Some("ryucad"), "{command}");
        let args: Vec<&str> = words.collect();
        self.run(&ryucad::ryucad_exe(), "work/cad", &args)
    }
}

fn fix() -> Fix {
    let dir = tempfile::tempdir().unwrap();
    let top = dir.path().canonicalize().unwrap();
    // On Windows it comes back as `\\?\C:\…`, which Git reads as no URL.
    let top = match top.to_str().unwrap().strip_prefix(r"\\?\") {
        Some(plain) => PathBuf::from(plain),
        None => top,
    };
    let f = Fix { _dir: dir, top };
    std::fs::create_dir_all(f.top.join("work")).unwrap();
    f.git("work", &["init", "-q", "-b", "main"]);
    f
}

/// The commands a message names, between backticks.
fn commands(m: &str) -> Vec<&str> {
    m.split('`').skip(1).step_by(2).collect()
}

/// How many `part`s ryucad's own BOM counts, which says of nothing that it
/// couldn't be counted.
fn counted(bom: &Value, part: &str) -> u64 {
    assert_eq!(bom["result"]["problems"], json!([]), "{bom}");
    bom["result"]["tree"]["children"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["part"] == part)
        .unwrap()["quantity"]["count"]
        .as_u64()
        .unwrap()
}

#[test]
fn a_fill_doesnt_build_and_a_linear_pattern_mends_it() {
    let f = fix();
    f.project("work/cad", CAD);
    f.assembly(&["--of", "a"]);
    // ryucad refuses to write this one.
    f.write(
        "work/cad/parts/top/features/ring.json",
        json!({"format": 24, "kind": "ryucad.feature", "type": "instance_pattern",
               "form": "feature", "instances": ["i2"],
               "on": {"instance": ["i1"], "feature": "fl"}}),
    );
    f.write(
        "work/cad/parts/top/part.json",
        json!({"features": ["i1", "i2", "ring"], "format": 2, "kind": "ryucad.part",
               "part_kind": "assembly"}),
    );
    f.catalogue();
    let m = f.said().unwrap();
    assert!(
        m.contains("unknown, not zero") && m.contains("i1/fl"),
        "{m}"
    );
    assert_eq!(commands(&m), ["ryucad rebuild top"], "{m}");
    let (ok, v) = f.follow("ryucad rebuild top");
    assert!(!ok, "{v}");
    let said = v.to_string();
    assert!(
        said.contains("fill_not_followed") && said.contains("ring"),
        "{said}"
    );
    // The way out it gives: a linear pattern.
    assert!(m.contains("follow a linear pattern instead"), "{m}");
    f.cad("work/cad", &["feature", "delete", "top", "ring"]);
    f.along_lin();
    assert!(f.follow("ryucad rebuild top").0);
    assert_eq!(f.said(), None);
}

#[test]
fn a_release_of_this_project_is_counted_by_ryucads_bom() {
    let f = fix();
    f.project("work/cad", CAD);
    f.release("work/cad");
    f.assembly(&["--of", "a", "--rev", "label:A"]);
    f.along_lin();
    f.catalogue();
    let m = f.said().unwrap();
    assert!(m.contains("unknown, not zero"), "{m}");
    assert!(m.contains("follows i1/lin at release A,"), "{m}");
    assert_eq!(commands(&m), ["ryucad bom top"], "{m}");
    let (ok, v) = f.follow("ryucad bom top");
    assert!(ok, "{v}");
    // The release's three places, not the working files' two.
    assert_eq!(counted(&v, "b"), 3, "{v}");
    // The same of a commit, which the command then names.
    f.commit("work", "a ring");
    let bom = f.plm(&["bom", "show", "TOP", "--rev", "HEAD"]);
    let m = bom["findings"].to_string();
    let command = commands(&m)
        .into_iter()
        .find(|c| c.starts_with("ryucad bom top --rev "))
        .unwrap_or_else(|| panic!("{m}"));
    let (ok, v) = f.follow(command);
    assert!(ok, "{v}");
    assert_eq!(counted(&v, "b"), 3, "{v}");
}

#[test]
fn another_projects_release_is_counted_once_it_is_fetched() {
    let f = fix();
    f.project("lib", LIB);
    f.git("lib", &["init", "-q", "-b", "main"]);
    f.release("lib");
    f.project("work/cad", CAD);
    let lib = f.top.join("lib");
    f.cad(
        "work/cad",
        &["deps", "add", lib.to_str().unwrap(), "--name", "lib"],
    );
    f.assembly(&["--of", "lib:a", "--rev", "label:A"]);
    f.along_lin();
    f.catalogue();
    let m = f.said().unwrap();
    assert!(m.contains("unknown, not zero"), "{m}");
    assert!(
        m.contains("follows i1/lin at release A of another project"),
        "{m}"
    );
    assert_eq!(commands(&m), ["ryucad bom top", "ryucad deps fetch"], "{m}");
    // Not fetched, ryucad's BOM doesn't pass for whole.
    std::fs::remove_dir_all(f.top.join("deps")).unwrap();
    let (_, v) = f.follow("ryucad bom top");
    assert!(v.to_string().contains("dependency_not_fetched"), "{v}");
    let (ok, v) = f.follow("ryucad deps fetch");
    assert!(ok, "{v}");
    let (ok, v) = f.follow("ryucad bom top");
    assert!(ok, "{v}");
    assert_eq!(counted(&v, "b"), 3, "{v}");
}
